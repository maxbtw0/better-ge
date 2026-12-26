//! Weight-Maps der Textur-Layer → kompakte GPU-Darstellung „Top-4 pro Texel“.
//!
//! Jeder `<Layer>` hat eine eigene 8-bit-Weight-Map (`*_weight.png`). Statt 86 Kanäle hochzuladen,
//! werden pro Texel die (höchstens) [`SLOTS`] stärksten Layer als Index + Gewicht gespeichert
//! (2 × RGBA8 = 8 Byte/Texel, mapUS 2048² = 32 MB statt 344 MB). Texel ohne jedes Gewicht bekommen
//! [`FALLBACK_INDEX`] (Renderer setzt den wählbaren Standard-Layer ein, ohne neu zu packen).
//!
//! mapUS [V]: Jeder Texel hat genau einen Layer mit Gewicht 255 (Summe immer 255, nie 0) – die
//! Weight-Maps sind eine geditherte Index-Karte; weiche Übergänge entstehen erst beim Rendern
//! (bilineare Gewichte + Höhen-Blending). Siehe `docs/format/terrain.md`.

use crate::grid::Grid;
use crate::{Error, Result};

/// Layer pro Texel.
pub const SLOTS: usize = 4;
/// Index-Wert für „Standard-Layer“ (Texel ohne Gewicht).
pub const FALLBACK_INDEX: u8 = 255;
/// Höchstens so viele Layer (Indizes 0..=254).
pub const MAX_LAYERS: usize = 255;

/// Statistik über die Gewichtssummen (Prüfung „alle Weight-Maps zusammen ergeben die Karte“).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeightStats {
    pub texels: u64,
    /// Texel mit Summe 0 (→ Standard-Layer).
    pub zero_sum: u64,
    /// Summen-Verteilung: [1..=127, 128..=254, 255, 256..=510, > 510].
    pub sum_hist: [u64; 5],
    /// Anzahl Texel nach Zahl der Layer mit Gewicht > 0 (Index = Anzahl).
    pub layers_per_texel: Vec<u64>,
    /// Texel mit mehr als [`SLOTS`] Layern (schwächste verworfen).
    pub truncated: u64,
    /// Texel mit Gewicht > 0 je Layer.
    pub coverage: Vec<u64>,
    /// Layer, deren Weight-Map eine andere Größe hatte (nächster Nachbar skaliert).
    pub resampled: Vec<usize>,
}

impl WeightStats {
    /// Größte vorkommende Layerzahl pro Texel (für die Shader-Schleife, ≤ [`SLOTS`]).
    pub fn max_layers_per_texel(&self) -> usize {
        self.layers_per_texel.iter().rposition(|&n| n > 0).unwrap_or(0)
    }

    fn merge(&mut self, o: &WeightStats) {
        self.texels += o.texels;
        self.zero_sum += o.zero_sum;
        self.truncated += o.truncated;
        for (a, b) in self.sum_hist.iter_mut().zip(o.sum_hist) {
            *a += b;
        }
        if self.layers_per_texel.len() < o.layers_per_texel.len() {
            self.layers_per_texel.resize(o.layers_per_texel.len(), 0);
        }
        for (a, b) in self.layers_per_texel.iter_mut().zip(&o.layers_per_texel) {
            *a += b;
        }
        for (a, b) in self.coverage.iter_mut().zip(&o.coverage) {
            *a += b;
        }
    }
}

/// Gepackte Gewichte: pro Texel bis zu [`SLOTS`] (Index, Gewicht), absteigend nach Gewicht;
/// leere Plätze haben Gewicht 0.
#[derive(Clone, Debug, PartialEq)]
pub struct PackedWeights {
    pub width: usize,
    pub height: usize,
    pub indices: Vec<[u8; SLOTS]>,
    pub weights: Vec<[u8; SLOTS]>,
    pub stats: WeightStats,
}

/// Packt die Weight-Maps (Index = Layer-Index; `None` = Datei fehlt, Layer trägt nichts bei).
/// Zielgröße = größte vorhandene Map; andere Größen werden per nächstem Nachbarn skaliert.
pub fn pack_weights(maps: &[Option<Grid<u8>>]) -> Result<PackedWeights> {
    if maps.len() > MAX_LAYERS {
        return Err(Error::Invalid(t!("{} layers, at most {MAX_LAYERS}", maps.len())));
    }
    let (width, height) = maps.iter().flatten().map(|g| (g.width, g.height)).max_by_key(|&(w, h)| w * h).ok_or_else(|| Error::Invalid(t!("no weight map exists").into()))?;
    let mut packer = WeightPacker::new(width, height, maps.len())?;
    packer.push(maps)?;
    packer.finish()
}

/// Eine Gruppe dekodierter Layer nach der anderen einarbeiten. Reihenfolge
/// entscheidet bei Gleichstand. Auch verworfene Gewichte zählen zur Statistik.
pub struct WeightPacker {
    packed: PackedWeights,
    count: Vec<u8>,
    sum: Vec<u16>, // maximal 255 * 255
    next: usize,
}

impl WeightPacker {
    pub fn new(width: usize, height: usize, layers: usize) -> Result<Self> {
        if layers > MAX_LAYERS || width == 0 || height == 0 {
            return Err(Error::Invalid(t!("Invalid number of layers or map size").into()));
        }
        let n = width.checked_mul(height).ok_or_else(|| Error::Invalid(t!("Weight map too large").into()))?;
        Ok(Self {
            packed: PackedWeights {
                width, height, indices: vec![[0; SLOTS]; n], weights: vec![[0; SLOTS]; n],
                stats: WeightStats { coverage: vec![0; layers], ..Default::default() },
            },
            count: vec![0; n], sum: vec![0; n], next: 0,
        })
    }

    pub fn push(&mut self, maps: &[Option<Grid<u8>>]) -> Result<()> {
        use rayon::prelude::*;
        let first = self.next;
        let p = &mut self.packed;
        let (width, height, layers) = (p.width, p.height, p.stats.coverage.len());
        if maps.len() > layers - first { return Err(Error::Invalid(t!("Too many layers").into())); }
        for (i, g) in maps.iter().enumerate() {
            if g.as_ref().is_some_and(|g| (g.width, g.height) != (width, height)) {
                p.stats.resampled.push(first + i);
            }
        }
        self.next += maps.len();
        let last_batch = self.next == layers;
        let rows_per = height.div_ceil(rayon::current_num_threads().min(16));
        let size = rows_per * width;
        let stats: Vec<_> = p.indices.par_chunks_mut(size).zip(p.weights.par_chunks_mut(size))
            .zip(self.count.par_chunks_mut(size)).zip(self.sum.par_chunks_mut(size))
            .enumerate().map(|(band, (((idx, wts), count), sum))| {
                let y0 = band * rows_per;
                let len = idx.len();
                let rows = len / width;
                let mut st = WeightStats { coverage: vec![0; layers], ..Default::default() };
                for (layer, m) in maps.iter().enumerate() {
                    let layer = first + layer;
                    let Some(g) = m else { continue };
                    let same = g.width == width && g.height == height;
                    let mut cov = 0u64;
                    for r in 0..rows {
                        let y = y0 + r;
                        let src_row = if same { y } else { (y * g.height / height).min(g.height - 1) };
                        let row = &g.data[src_row * g.width..][..g.width];
                        for x in 0..width {
                            let w = if same { row[x] } else { row[(x * g.width / width).min(g.width - 1)] };
                            if w == 0 {
                                continue;
                            }
                            cov += 1;
                            let i = r * width + x;
                            sum[i] += w as u16;
                            insert(&mut idx[i], &mut wts[i], count[i] as usize, layer as u8, w);
                            count[i] = count[i].saturating_add(1);
                        }
                    }
                    st.coverage[layer] += cov;
                }
                if last_batch {
                    st.texels = len as u64;
                    st.layers_per_texel = vec![0; layers.max(SLOTS) + 1];
                    let last = st.layers_per_texel.len() - 1;
                    for i in 0..len {
                        let c = count[i] as usize;
                        st.layers_per_texel[c.min(last)] += 1;
                        if c > SLOTS {
                            st.truncated += 1;
                        }
                        let s = sum[i];
                        match s {
                            0 => {
                                st.zero_sum += 1;
                                idx[i] = [FALLBACK_INDEX, 0, 0, 0];
                                wts[i] = [255, 0, 0, 0];
                            }
                            1..=127 => st.sum_hist[0] += 1,
                            128..=254 => st.sum_hist[1] += 1,
                            255 => st.sum_hist[2] += 1,
                            256..=510 => st.sum_hist[3] += 1,
                            _ => st.sum_hist[4] += 1,
                        }
                    }
                }
                st
            }).collect();
        for st in stats { p.stats.merge(&st); }
        Ok(())
    }

    pub fn finish(self) -> Result<PackedWeights> {
        if self.next != self.packed.stats.coverage.len() {
            return Err(Error::Invalid(t!("Incomplete weight maps").into()));
        }
        Ok(self.packed)
    }
}


/// Fügt (layer, w) in die absteigend sortierte Liste ein (`filled` = bisher gesehene Layer dieses Texels).
/// Bei gleichem Gewicht bleibt der frühere Layer vorn.
fn insert(idx: &mut [u8; SLOTS], wts: &mut [u8; SLOTS], filled: usize, layer: u8, w: u8) {
    let used = filled.min(SLOTS);
    let mut pos = used;
    while pos > 0 && wts[pos - 1] < w {
        pos -= 1;
    }
    if pos >= SLOTS {
        return; // schwächer als alle vier
    }
    let end = if used < SLOTS { used } else { SLOTS - 1 };
    let mut k = end;
    while k > pos {
        idx[k] = idx[k - 1];
        wts[k] = wts[k - 1];
        k -= 1;
    }
    idx[pos] = layer;
    wts[pos] = w;
}

/// sRGB-Byte → linear.
pub fn srgb_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// linear → sRGB-Byte.
pub fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// Ein einzelner Farbtexel, identisch für Vollaufbau und Pinsel.
#[inline]
pub fn color_texel(p: &PackedWeights, colors: &[[f32; 3]], fallback: usize, i: usize) -> [u8; 4] {
    let color = |i: u8| -> [f32; 3] {
        let l = if i == FALLBACK_INDEX { fallback } else { i as usize };
        colors.get(l).copied().unwrap_or([0.1, 0.12, 0.06])
    };
    let (idx, w) = (p.indices[i], p.weights[i]);
    let mut acc = [0.0f32; 3];
    let mut tot = 0.0;
    for s in 0..SLOTS {
        if w[s] == 0 {
            continue;
        }
        let c = color(idx[s]);
        let f = w[s] as f32;
        for (a, c) in acc.iter_mut().zip(c) {
            *a += c * f;
        }
        tot += f;
    }
    let tot = if tot > 0.0 { tot } else { 1.0 };
    [linear_to_srgb(acc[0] / tot), linear_to_srgb(acc[1] / tot), linear_to_srgb(acc[2] / tot), 255]
}

/// Farbkarte für die Ferne (GIANTS: `lodTextureSize`): pro Texel gewichtetes Mittel der Layer-Mittelfarben
/// (`colors` linear RGB je Layer, `fallback` für [`FALLBACK_INDEX`]). Ergebnis RGBA8 sRGB, Größe wie `p`.
pub fn color_map(p: &PackedWeights, colors: &[[f32; 3]], fallback: usize) -> Vec<u8> {
    let mut out = vec![0u8; p.width * p.height * 4];
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16);
    let per = p.indices.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (k, chunk) in out.chunks_mut(per * 4).enumerate() {
            s.spawn(move || {
                for (j, px) in chunk.chunks_exact_mut(4).enumerate() {
                    let i = k * per + j;
                    px.copy_from_slice(&color_texel(p, colors, fallback, i));
                }
            });
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(w: usize, h: usize, v: &[u8]) -> Option<Grid<u8>> {
        Some(Grid::from_vec(w, h, v.to_vec()))
    }

    #[test]
    fn top_n_sorted_with_fallback_and_stats() {
        // 2×2: Texel 0 = A 255; Texel 1 = A 100 + B 155; Texel 2 = nichts; Texel 3 = A 50 + B 50 + C 10 + D 5 + E 140
        let maps = vec![
            g(2, 2, &[255, 100, 0, 50]),
            g(2, 2, &[0, 155, 0, 50]),
            g(2, 2, &[0, 0, 0, 10]),
            g(2, 2, &[0, 0, 0, 5]),
            g(2, 2, &[0, 0, 0, 140]),
            None, // fehlende Datei
        ];
        let p = pack_weights(&maps).unwrap();
        assert_eq!((p.width, p.height), (2, 2));
        assert_eq!((p.indices[0], p.weights[0]), ([0, 0, 0, 0], [255, 0, 0, 0]));
        assert_eq!((p.indices[1], p.weights[1]), ([1, 0, 0, 0], [155, 100, 0, 0]), "absteigend");
        assert_eq!((p.indices[2], p.weights[2]), ([FALLBACK_INDEX, 0, 0, 0], [255, 0, 0, 0]), "Summe 0 → Standard-Layer");
        // 5 Layer: D (5) fällt weg; A/B gleich → früherer zuerst
        assert_eq!((p.indices[3], p.weights[3]), ([4, 0, 1, 2], [140, 50, 50, 10]));
        let s = &p.stats;
        assert_eq!((s.texels, s.zero_sum, s.truncated), (4, 1, 1));
        assert_eq!(s.sum_hist, [0, 0, 3, 0, 0], "Summen 255, 255, (0), 255");
        assert_eq!(&s.layers_per_texel[..6], &[1, 1, 1, 0, 0, 1]);
        assert_eq!(s.max_layers_per_texel(), 5);
        assert_eq!(s.coverage, vec![3, 2, 1, 1, 1, 0]);
    }

    #[test]
    fn batches_preserve_ties_resampling_and_statistics() {
        let maps = vec![g(2, 1, &[10, 0]), None, g(1, 1, &[10]), g(2, 1, &[20, 0]),
                        g(2, 1, &[10, 0]), g(2, 1, &[10, 0]), g(2, 1, &[255, 0])];
        let expected = pack_weights(&maps).unwrap();
        assert_eq!(expected.indices[0], [6, 3, 0, 2]);
        assert_eq!(expected.stats.truncated, 1);
        for size in 1..maps.len() {
            let mut p = WeightPacker::new(2, 1, maps.len()).unwrap();
            for batch in maps.chunks(size) { p.push(batch).unwrap(); }
            assert_eq!(p.finish().unwrap(), expected);
        }
    }

    #[test]
    fn insert_keeps_four_strongest() {
        let (mut i, mut w) = ([0u8; 4], [0u8; 4]);
        for (n, (l, v)) in [(0u8, 10u8), (1, 30), (2, 20), (3, 5), (4, 25), (5, 1)].into_iter().enumerate() {
            insert(&mut i, &mut w, n, l, v);
        }
        assert_eq!((i, w), ([1, 4, 2, 0], [30, 25, 20, 10]));
    }

    #[test]
    fn different_sizes_are_resampled_and_errors() {
        let maps = vec![g(4, 4, &[255; 16]), g(2, 2, &[0, 200, 0, 0])];
        let p = pack_weights(&maps).unwrap();
        assert_eq!((p.width, p.stats.resampled.clone()), (4, vec![1]));
        // Texel (2,0) liegt im Quell-Texel (1,0) = 200
        assert_eq!((p.indices[2], p.weights[2]), ([0, 1, 0, 0], [255, 200, 0, 0]));
        assert_eq!(p.stats.sum_hist[3], 4, "Summen 455 im oberen rechten Viertel");
        assert!(pack_weights(&[None, None]).is_err());
        assert!(pack_weights(&vec![None; 300]).is_err());
    }

    #[test]
    fn large_map_parallel_bands_match() {
        // 64×37 (Zeilenzahl nicht durch Threads teilbar): Gewicht je Layer an Position abhängig
        let (w, h) = (64, 37);
        let maps: Vec<_> = (0..3).map(|l| Some(Grid::from_vec(w, h, (0..w * h).map(|i| ((i * (l + 1)) % 256) as u8).collect()))).collect();
        let p = pack_weights(&maps).unwrap();
        for i in [0usize, 5, 1000, w * h - 1] {
            let mut v: Vec<(u8, u8)> = (0..3).map(|l| (((i * (l + 1)) % 256) as u8, l as u8)).filter(|x| x.0 > 0).collect();
            v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            for (k, (wt, l)) in v.iter().enumerate() {
                assert_eq!((p.weights[i][k], p.indices[i][k]), (*wt, *l), "Texel {i}");
            }
        }
        assert_eq!(p.stats.texels, (w * h) as u64);
    }

    #[test]
    fn color_map_blends_linear_and_uses_fallback() {
        let maps = vec![g(2, 1, &[255, 0]), g(2, 1, &[0, 0])];
        let mut p = pack_weights(&maps).unwrap();
        let colors = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let c = color_map(&p, &colors, 1);
        assert_eq!(&c[..8], &[255, 0, 0, 255, 0, 0, 255, 255], "Texel 1 = Fallback-Layer 1");
        // halbe/halbe Mischung linear → sRGB 188
        p.indices[0] = [0, 1, 0, 0];
        p.weights[0] = [100, 100, 0, 0];
        let c = color_map(&p, &colors, 1);
        assert_eq!(&c[..4], &[188, 0, 188, 255]);
        assert_eq!(linear_to_srgb(srgb_to_linear(77)), 77);
    }

    /// mapUS: Statistik der Weight-Summen (Aussage „alle Weight-Maps zusammen = komplette Karte“).
    #[test]
    fn map_us_weight_sums() {
        let base = std::path::Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/mapUS/data");
        let i3d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !base.exists() || !i3d.exists() {
            return;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&i3d).unwrap()).into_owned();
        // weightMapId → File (kleiner Parser, terrain hängt nicht von scene ab)
        let attr = |s: &str, k: &str| s.split(&format!(" {k}=\"")).nth(1).and_then(|r| r.split('"').next()).map(str::to_string);
        let files: std::collections::HashMap<String, String> =
            text.lines().filter(|l| l.trim_start().starts_with("<File ")).filter_map(|l| Some((attr(l, "fileId")?, attr(l, "filename")?))).collect();
        let layers: Vec<String> = text.lines().filter(|l| l.trim_start().starts_with("<Layer ")).filter_map(|l| attr(l, "weightMapId")).collect();
        assert_eq!(layers.len(), 86);
        let t = std::time::Instant::now();
        let maps: Vec<Option<Grid<u8>>> = layers
            .iter()
            .map(|id| {
                let f = files[id].replace("$data/maps/mapUS/data", &base.to_string_lossy());
                crate::png_io::load_weight(&f).ok()
            })
            .collect();
        let load = t.elapsed();
        let t = std::time::Instant::now();
        let p = pack_weights(&maps).unwrap();
        let s = &p.stats;
        eprintln!(
            "mapUS Weights: {}×{}, laden {:.0} ms, packen {:.0} ms; Summe 0: {} Texel; Summen-Histogramm [1-127, 128-254, 255, 256-510, >510] = {:?}; Layer pro Texel {:?}; abgeschnitten {}; ungenutzte Layer {}",
            p.width, p.height, load.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3, s.zero_sum, s.sum_hist,
            &s.layers_per_texel[..6], s.truncated, s.coverage.iter().filter(|&&c| c == 0).count()
        );
        assert!(maps.iter().all(Option::is_some));
        assert_eq!((p.width, p.height), (2048, 2048));
        assert_eq!(s.zero_sum, 0, "[V] kein Texel ohne Layer");
        assert_eq!(s.sum_hist[2], s.texels, "[V] Summe überall genau 255");
        assert_eq!(s.max_layers_per_texel(), 1, "[V] genau ein Layer pro Texel (geditherte Index-Karte)");
    }

    /// [V] GIANTS rendert die Basis-Layer aus derselben geditherten Index-Karte: `lodTypeMap` des terrainShader
    /// (`mapUS.i3d.terrain.lod.type.cache`, 12 B Header + 2048² × 2 Byte) hat in Byte 0 je Texel genau den
    /// Index des Layers mit Gewicht 255 – 01/02-Varianten eines CombinedLayers bleiben getrennte Indizes (kein
    /// Zusammenfassen zum CombinedLayer, kein Rauschen beim Rendern). Byte 1 = LOD-Index (fast überall 255).
    #[test]
    fn map_us_lod_type_cache_is_dithered_index() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let base = std::path::Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/mapUS/data");
        let (Ok(cache), Ok(text)) = (std::fs::read(root.join("mapUS.i3d.terrain.lod.type.cache")), std::fs::read(root.join("mapUS.i3d"))) else {
            return;
        };
        if !base.exists() {
            return;
        }
        let text = String::from_utf8_lossy(&text).into_owned();
        let attr = |s: &str, k: &str| s.split(&format!(" {k}=\"")).nth(1).and_then(|r| r.split('"').next()).map(str::to_string);
        let files: std::collections::HashMap<String, String> =
            text.lines().filter(|l| l.trim_start().starts_with("<File ")).filter_map(|l| Some((attr(l, "fileId")?, attr(l, "filename")?))).collect();
        let maps: Vec<Option<Grid<u8>>> = text
            .lines()
            .filter(|l| l.trim_start().starts_with("<Layer "))
            .filter_map(|l| attr(l, "weightMapId"))
            .map(|id| crate::png_io::load_weight(files[&id].replace("$data/maps/mapUS/data", &base.to_string_lossy())).ok())
            .collect();
        let p = pack_weights(&maps).unwrap();
        assert_eq!(cache.len(), 12 + p.width * p.height * 2);
        let px = &cache[12..];
        let same = (0..p.width * p.height).filter(|&i| px[2 * i] == p.indices[i][0]).count();
        let lod_none = (0..p.width * p.height).filter(|&i| px[2 * i + 1] == 255).count();
        eprintln!("lod.type.cache: Index gleich an {same} / {} Texeln, LOD-Index 255 an {lod_none}", p.width * p.height);
        assert_eq!(same, p.width * p.height);
    }
}
