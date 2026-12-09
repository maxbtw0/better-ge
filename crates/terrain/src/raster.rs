//! Polygon → Texel einer Karte (Density Map / Info-Layer), die `size` m Kantenlänge zentriert um den Ursprung
//! des Terrains abdeckt.
//!
//! Abbildung wie im GE-Skript (`worldPosToLocalInfoLayerPos`): Texel `i = floor(N · (x + size/2) / size)`, also
//! deckt Texel `i` das Intervall `[i, i+1) · size/N − size/2`; Zeile 0 = kleinstes z.
//!
//! **GE-Regel** ([`polygon_ge`], [V] T8: alle 78 mapUS-Felder vom GE-Field-Toolkit neu gemalt): ein Texel gehört
//! zum Polygon, wenn sein Quadrat, um `grow` Texel je Seite vergrößert, das Polygon **echt** schneidet (bloßes
//! Berühren zählt nicht). Info-Layer (GRLE, farmlands 2 m/Texel): `grow` = ½ → 0 Abweichungen bei 340 000 Pixeln.
//! Density Maps (GDM, Boden 0,5 m/Texel): `grow` = 0 → 3 bzw. 10 Pixel Abweichung bei 5,1 Mio. (Rundung).
//! [`polygon`] (Texelmitte im Polygon) ist kleiner und bleibt nur als Referenz.

/// Ergebnis: Rechteck `x0, y0, w, h` (Texel) und Maske (zeilenweise `w × h`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Raster {
    pub x0: usize,
    pub y0: usize,
    pub w: usize,
    pub h: usize,
    pub mask: Vec<bool>,
}

impl Raster {
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn count(&self) -> usize {
        self.mask.iter().filter(|&&b| b).count()
    }

    /// Alle Texel im Polygon (absolute Koordinaten).
    pub fn texels(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.h).flat_map(move |y| (0..self.w).filter(move |&x| self.mask[y * self.w + x]).map(move |x| (self.x0 + x, self.y0 + y)))
    }
}

/// Rastert ein Polygon (lokale Terrain-Koordinaten x/z in m) auf eine `n × n`-Karte über `size` m.
pub fn polygon(points: &[(f32, f32)], size: f32, n: usize) -> Raster {
    if points.len() < 3 || n == 0 || size <= 0.0 {
        return Raster::default();
    }
    let texel = size as f64 / n as f64;
    let half = size as f64 * 0.5;
    let to_t = |v: f32| (v as f64 + half) / texel; // kontinuierliche Texelkoordinate
    let pts: Vec<(f64, f64)> = points.iter().map(|&(x, z)| (to_t(x), to_t(z))).collect();
    let (mut lo_x, mut hi_x, mut lo_y, mut hi_y) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(x, y) in &pts {
        lo_x = lo_x.min(x);
        hi_x = hi_x.max(x);
        lo_y = lo_y.min(y);
        hi_y = hi_y.max(y);
    }
    // Texel j, deren Mitte j + 0.5 im Bereich liegt
    let clamp = |v: f64| v.clamp(0.0, n as f64) as usize;
    let (x0, x1) = (clamp((lo_x - 0.5).ceil()), clamp((hi_x - 0.5).floor() + 1.0));
    let (y0, y1) = (clamp((lo_y - 0.5).ceil()), clamp((hi_y - 0.5).floor() + 1.0));
    if x1 <= x0 || y1 <= y0 {
        return Raster::default();
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let mut mask = vec![false; w * h];
    let mut xs: Vec<f64> = Vec::new();
    for row in 0..h {
        let cy = (y0 + row) as f64 + 0.5;
        xs.clear();
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[j]);
            if (a.1 > cy) != (b.1 > cy) {
                xs.push((b.0 - a.0) * (cy - a.1) / (b.1 - a.1) + a.0);
            }
            j = i;
        }
        xs.sort_by(f64::total_cmp);
        for pair in xs.chunks_exact(2) {
            // Mitte c = i + 0.5 mit pair[0] <= c < pair[1]
            let s = ((pair[0] - 0.5).ceil().max(x0 as f64)) as i64;
            let e = ((pair[1] - 0.5).ceil().min(x1 as f64)) as i64; // exklusiv
            for x in s.max(x0 as i64)..e {
                mask[row * w + (x as usize - x0)] = true;
            }
        }
    }
    Raster { x0, y0, w, h, mask }
}

/// Vergrößerung je Seite (Texel) der GE-Regel für Info-Layer (GRLE) [V T8].
pub const GROW_INFO_LAYER: f64 = 0.5;
/// Vergrößerung je Seite (Texel) der GE-Regel für Density Maps (GDM) [V T8].
pub const GROW_DENSITY_MAP: f64 = 0.0;

/// GE-Rasterung: Texel, deren um `grow` Texel vergrößertes Quadrat das Polygon echt schneidet.
pub fn polygon_ge(points: &[(f32, f32)], size: f32, n: usize, grow: f64) -> Raster {
    if points.len() < 3 || n == 0 || size <= 0.0 {
        return Raster::default();
    }
    let texel = size as f64 / n as f64;
    let half = size as f64 * 0.5;
    let pts: Vec<(f64, f64)> = points.iter().map(|&(x, z)| ((x as f64 + half) / texel, (z as f64 + half) / texel)).collect();
    let h = 0.5 + grow; // halbe Kantenlänge des Prüfquadrats um die Texelmitte (i + 0.5)
    let (mut lo_x, mut hi_x, mut lo_y, mut hi_y) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(x, y) in &pts {
        lo_x = lo_x.min(x);
        hi_x = hi_x.max(x);
        lo_y = lo_y.min(y);
        hi_y = hi_y.max(y);
    }
    // Texel i mit (i + 0.5 − h, i + 0.5 + h) ∩ (lo, hi) ≠ ∅
    let range = |lo: f64, hi: f64| -> (usize, usize) {
        let a = (lo - 0.5 - h).floor().max(0.0);
        let b = ((hi - 0.5 + h).ceil() + 1.0).min(n as f64).max(a);
        (a as usize, b as usize)
    };
    let (x0, x1) = range(lo_x, hi_x);
    let (y0, y1) = range(lo_y, hi_y);
    if x1 <= x0 || y1 <= y0 {
        return Raster::default();
    }
    let (w, hgt) = (x1 - x0, y1 - y0);
    // 1) Quadrat liegt (mit seiner Mitte) im Polygon
    let inner = polygon(points, size, n);
    let mut mask = vec![false; w * hgt];
    for (x, y) in inner.texels() {
        if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
            mask[(y - y0) * w + (x - x0)] = true;
        }
    }
    // 2) eine Kante schneidet das offene Quadrat (Trennachsen: x, z, Kantennormale)
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (a, b) = (pts[j], pts[i]);
        j = i;
        let (ex0, ex1) = range(a.0.min(b.0), a.0.max(b.0));
        let (ey0, ey1) = range(a.1.min(b.1), a.1.max(b.1));
        let (nx, nz) = (-(b.1 - a.1), b.0 - a.0);
        let lim = h * (nx.abs() + nz.abs());
        for ty in ey0.max(y0)..ey1.min(y1) {
            let cy = ty as f64 + 0.5;
            if !(a.1.min(b.1) < cy + h && a.1.max(b.1) > cy - h) {
                continue;
            }
            for tx in ex0.max(x0)..ex1.min(x1) {
                let cx = tx as f64 + 0.5;
                if a.0.min(b.0) < cx + h && a.0.max(b.0) > cx - h && (nx * (cx - a.0) + nz * (cy - a.1)).abs() < lim {
                    mask[(ty - y0) * w + (tx - x0)] = true;
                }
            }
        }
    }
    Raster { x0, y0, w, h: hgt, mask }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_aligned_square_covers_exact_texels() {
        // 2048 m, 4096 Texel → 0,5 m/Texel. Quadrat 0..30 m → Texel 2048..2108 (60 × 60)
        let r = polygon(&[(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)], 2048.0, 4096);
        assert_eq!((r.x0, r.y0, r.w, r.h), (2048, 2048, 60, 60));
        assert_eq!(r.count(), 3600);
        // Umlaufsinn egal
        let r2 = polygon(&[(0.0, 30.0), (30.0, 30.0), (30.0, 0.0), (0.0, 0.0)], 2048.0, 4096);
        assert_eq!(r, r2);
    }

    #[test]
    fn triangle_area_matches_texel_count() {
        let r = polygon(&[(-100.0, -100.0), (100.0, -100.0), (-100.0, 100.0)], 2048.0, 2048);
        let area = 200.0 * 200.0 / 2.0;
        assert!(((r.count() as f64) - area).abs() < 250.0, "{}", r.count());
    }

    /// GE-Regel (T8, alle 78 mapUS-Felder von GE neu gemalt): Texel-Quadrat um `grow` Texel vergrößert schneidet das
    /// Polygon echt (Berühren zählt nicht). Info-Layer (GRLE): grow 0,5; Density Maps (GDM): grow 0.
    #[test]
    fn ge_rule_axis_aligned_square() {
        // 0..30 m auf 2-m-Karte (1024 Texel über 2048 m): 15 × 15 innen, GRLE-Regel → Ring von 1 Texel → 17 × 17
        let sq = [(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)];
        let r = polygon_ge(&sq, 2048.0, 1024, GROW_INFO_LAYER);
        assert_eq!(r.count(), 289);
        let xs: Vec<usize> = r.texels().map(|t| t.0).collect();
        assert_eq!((xs.iter().min(), xs.iter().max()), (Some(&511), Some(&527)), "Ring: Texel 511 … 527");
        // GDM-Regel: Kanten auf Texelgrenzen → genau die überdeckten Texel
        let r = polygon_ge(&sq, 2048.0, 4096, GROW_DENSITY_MAP);
        assert_eq!(r.count(), 3600);
        assert_eq!(r.texels().map(|t| t.0).min(), Some(2048));
    }

    /// fieldT8 aus tests/T8_fields: GE malte 742 Farmland- (2 m) und 10 004 Boden-Pixel (0,5 m), unsere alte
    /// Mitte-Regel nur 616 bzw. 9 756.
    #[test]
    fn ge_rule_matches_t8_field_counts() {
        let c = (-576.0f32, 448.0f32);
        let offs = [(-28.0, -25.0), (25.0, -29.0), (31.0, -3.0), (12.0, 4.0), (21.0, 27.0), (-9.0, 18.0), (-27.0, 23.0)];
        let pts: Vec<(f32, f32)> = offs.iter().map(|&(dx, dz)| (c.0 + dx, c.1 + dz)).collect();
        assert_eq!(polygon(&pts, 2048.0, 1024).count(), 616);
        assert_eq!(polygon_ge(&pts, 2048.0, 1024, GROW_INFO_LAYER).count(), 742);
        let g = polygon_ge(&pts, 2048.0, 4096, GROW_DENSITY_MAP).count();
        assert!(g.abs_diff(10_004) <= 4, "{g}");
    }

    #[test]
    fn clipped_at_map_border() {
        let r = polygon(&[(1000.0, 1000.0), (1100.0, 1000.0), (1100.0, 1100.0), (1000.0, 1100.0)], 2048.0, 2048);
        assert_eq!((r.x0 + r.w, r.y0 + r.h), (2048, 2048));
        assert_eq!(r.count(), 24 * 24);
        assert!(polygon(&[(5000.0, 0.0), (5100.0, 0.0), (5100.0, 10.0)], 2048.0, 2048).is_empty());
    }
}
