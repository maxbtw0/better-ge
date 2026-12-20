//! Terrain-Textur-Layer der geöffneten Map: Weight-Maps im Hintergrund laden und packen (Top-4 pro Texel),
//! Layer-Tabelle aus den geladenen Texturen bauen, Fern-Farbkarte erzeugen.
//!
//! Ablauf: [`TerrainTexState::start`] parst `<Layers>` und startet den Weight-Thread (Terrain ist bis dahin
//! einfarbig); die Detail-/Normal-/Height-Texturen lädt der [`TextureManager`] (Binding-Array, Cache).
//! [`TerrainTexState::pump`] lädt fertige Weights hoch, aktualisiert die Layer-Tabelle, sobald Texturen
//! ankommen, und erzeugt die Farbkarte (Layer-Mittelfarben aus den Vorschaubildern), wenn alle Diffuse Maps da sind.

use std::path::{Path, PathBuf};
use rayon::prelude::*;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
#[cfg(test)]
use terrain::weights::pack_weights;
use std::time::Instant;

use render::assets::TextureData;
use render::{GroundLayerDesc, GroundTables, SceneRenderer, TerrainLayerDesc, TerrainWeightsRef};
use scene::{MapDocument, PlaneImage, TerrainLayers};
use terrain::weights::{color_map, WeightPacker, srgb_to_linear, PackedWeights};
use terrain::Grid;

use crate::textures::{TexState, TextureManager};

/// Ergebnis des Weight-Threads.
pub struct WeightsResult {
    pub packed: PackedWeights,
    pub load_ms: f64,
    pub pack_ms: f64,
    /// Layer ohne ladbare Weight-Map (Name, Grund).
    pub missing: Vec<(String, String)>,
}

#[derive(Default)]
pub struct TerrainTexState {
    pub layers: Option<TerrainLayers>,
    weights_rx: Option<Receiver<Result<WeightsResult, String>>>,
    color_mips: Option<ColorMips>,
    colors: Vec<[f32; 3]>,
    patches: Vec<[usize; 4]>,
    color_rx: Option<Receiver<(TextureData, f64)>>,
    /// Farbkarte gebaut für (Fallback-Layer, Layerfarben).
    color_key: Option<(usize, Vec<[u32; 3]>)>,
    started: Option<Instant>,
    /// Fallback-Layer, mit dem die Layer-Tabelle zuletzt gesetzt wurde.
    pub fallback: usize,
    reported: bool,
    /// Feldboden: fileId der Ground-Density-Map (Data Plane) und Lade-Thread.
    pub ground_file: Option<u32>,
    ground_rx: Option<Receiver<GroundMapResult>>,
    /// Displacement-Maps (Grund-Layer, dann Overlays) im Hintergrund.
    disp_rx: Option<Receiver<TerrainDisplacement>>,
    /// Je Array-Ebene (Grund-Layer, dann Overlays): Displacement-Map geladen.
    disp_present: Vec<bool>,
    /// Anzahl Grund-Layer im Displacement-Array (Overlays beginnen dahinter).
    disp_base: usize,
    /// Layer wurden eingefügt/gelöscht: gepackte Weights des Dokuments vollständig neu hochladen.
    upload_weights: bool,

}

/// Displacement-Maps (Grund-Layer, dann Overlays = Ebenen des gemeinsamen Arrays) im Hintergrund laden.
/// Rückgabe: Empfänger und Anzahl der Grund-Layer-Ebenen.
fn spawn_displacement(layers: &TerrainLayers) -> (Receiver<TerrainDisplacement>, usize) {
    let base: Vec<Option<PathBuf>> = layers.layers.iter().take(render::MAX_TERRAIN_LAYERS).map(|l| l.displacement.clone()).collect();
    let disp_base = base.len().min(MAX_DISPLACEMENT_LAYERS);
    let mut disp_paths: Vec<Option<PathBuf>> = base.into_iter().take(disp_base).collect();
    if layers.ground.is_some() {
        disp_paths.extend(layers.overlays.iter().take(render::MAX_GROUND_LAYERS).map(|o| o.displacement.clone()));
    }
    disp_paths.truncate(MAX_DISPLACEMENT_LAYERS);
    let (dtx, drx) = channel();
    let _ = std::thread::Builder::new().name("terrain-displacement".into()).spawn(move || {
        let _ = dtx.send(load_displacement(&disp_paths));
    });
    (drx, disp_base)
}

/// Ergebnis des Ground-Map-Threads: (Kantenlänge, Werte) oder Fehlertext.
type GroundMapResult = Result<(u32, Vec<u16>), String>;

/// Kantenlänge der Displacement-Ebenen (mapUS: alle 32²; andere Größen werden darauf abgetastet).
pub const DISPLACEMENT_SIZE: u32 = 32;
/// Höchstzahl Ebenen im Displacement-Array (wgpu-Standardlimit `max_texture_array_layers`).
pub const MAX_DISPLACEMENT_LAYERS: usize = 256;

/// Displacement-Maps: R8-Ebenen à [`DISPLACEMENT_SIZE`]², fehlende = 128 (neutral).
pub struct TerrainDisplacement {
    pub layers: u32,
    pub data: Vec<u8>,
    pub present: Vec<bool>,
}

impl TerrainTexState {
    /// Layer parsen, Weight-Maps im Hintergrund laden. `notify` weckt die UI.
    pub fn start(map: &MapDocument, notify: impl Fn() + Send + 'static) -> Self {
        let Some(layers) = map.terrain_layers().filter(|l| !l.layers.is_empty()) else {
            return Self::default();
        };
        for l in &layers.layers {
            for (attr, id) in &l.unresolved {
                tracing::warn!("Terrain-Layer {}: {attr}=\"{id}\" ohne <File>", l.name);
            }
        }
        if layers.layers.len() > render::MAX_TERRAIN_LAYERS {
            tracing::warn!("Terrain: {} Layer, nur die ersten {} werden dargestellt", layers.layers.len(), render::MAX_TERRAIN_LAYERS);
        }
        let paths: Vec<(String, Option<PathBuf>)> =
            layers.layers.iter().take(render::MAX_TERRAIN_LAYERS).map(|l| (l.name.clone(), l.weight.clone())).collect();
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("terrain-weights".into()).spawn(move || {
            let _ = tx.send(crate::workers().install(|| load_and_pack(&paths)));
            notify();
        });
        tracing::info!(
            "Terrain: {} Textur-Layer, {} CombinedLayer, {} OverlayLayer, {} CombinedOverlayLayer",
            layers.layers.len(),
            layers.combined.len(),
            layers.overlays.len(),
            layers.combined_overlays.len()
        );
        // Feldboden: Ground-Density-Map (terrainDetail) im Hintergrund dekodieren
        let mut ground_file = None;
        let mut ground_rx = None;
        if let Some(g) = &layers.ground {
            match map.plane_def_by_name(&g.name) {
                Some(def) => {
                    let path = map.path_config().resolve(&map.base_dir(), &def.disk_filename());
                    let (tx, rx) = channel();
                    let _ = std::thread::Builder::new().name("terrain-ground".into()).spawn(move || {
                        let _ = tx.send(load_ground_map(&path));
                    });
                    ground_file = Some(def.file_id);
                    ground_rx = Some(rx);
                }
                None => tracing::warn!("Feldboden: DetailLayer {} ohne Datei", g.name),
            }
        }
        let (drx, disp_base) = spawn_displacement(&layers);
        Self {
            layers: Some(layers),
            weights_rx: Some(rx),
            started: Some(Instant::now()),
            ground_file,
            ground_rx,
            disp_rx: Some(drx),
            disp_base,
            ..Default::default()
        }
    }

    /// `<Layers>` im Dokument geändert (Bodentextur angelegt/gelöscht, Texturen getauscht, Einstellungen): Layer neu
    /// lesen, Displacement neu laden, Weights des Dokuments komplett hochladen und die Farbkarte neu bauen. Die
    /// Weight-Maps selbst kommen aus dem Dokument (umnummeriert), nicht von der Platte.
    pub fn reload_layers(&mut self, map: &MapDocument) {
        let Some(layers) = map.terrain_layers() else {
            self.layers = None;
            return;
        };
        let count_changed = self.layers.as_ref().is_none_or(|l| {
            l.layers.len() != layers.layers.len() || l.layers.iter().zip(&layers.layers).any(|(a, b)| a.displacement != b.displacement)
        });
        if count_changed {
            let (rx, base) = spawn_displacement(&layers);
            self.disp_rx = Some(rx);
            self.disp_base = base;
            self.disp_present.clear();
        }
        self.layers = Some(layers);
        self.upload_weights = true;
        self.color_key = None;
        self.patches.clear();
    }

    pub fn weights_edited(&mut self, rect: [usize; 4]) {
        // Vor dem ersten Snapshot sind alle Änderungen bereits im Vollaufbau enthalten.
        if self.color_mips.is_some() || self.color_rx.is_some() {
            self.patches.push(rect);
        }
    }

    /// Noch etwas zu tun (Weights oder Farbkarte im Bau)?
    pub fn busy(&self) -> bool {
        self.weights_rx.is_some() || self.color_rx.is_some() || self.ground_rx.is_some() || self.disp_rx.is_some()
    }

    /// Index des Fallback-Layers zum Konfigurationsnamen (leer = automatisch).
    pub fn fallback_index(&self, name: &str) -> usize {
        self.layers.as_ref().and_then(|l| l.fallback_by_name(name)).unwrap_or(0)
    }

    /// Fertige Weights hochladen, Layer-Tabelle aktualisieren (`textures_changed` = Texturen kamen an),
    /// Farbkarte bauen/hochladen. `true`, wenn sich am Bild etwas ändert.
    #[allow(clippy::too_many_arguments)]
    pub fn pump(
        &mut self,
        device: &render::wgpu::Device,
        queue: &render::wgpu::Queue,
        renderer: &mut SceneRenderer,
        map: &mut MapDocument,
        tm: Option<&TextureManager>,
        fallback: usize,
        textures_changed: bool,
    ) -> bool {
        let Some(layers) = &self.layers else { return false };
        let mut changed = false;
        // Ground-Map fertig → hochladen. Wurde die Plane inzwischen im Dokument bearbeitet (Field Toolkit), gilt
        // deren Stand statt der Datei.
        if let Some(rx) = &self.disp_rx {
            match rx.try_recv() {
                Ok(disp) => {
                    self.disp_rx = None;
                    let view = layers.displacement.map_or((25.0, 5.0), |d| (d.view_distance, d.blend_out_distance));
                    let n = disp.present.iter().filter(|p| **p).count();
                    renderer.set_terrain_displacement(
                        device,
                        queue,
                        (n > 0).then_some(&render::TerrainDisplacementRef { size: DISPLACEMENT_SIZE, layers: disp.layers, data: &disp.data }),
                        view,
                    );
                    tracing::info!("Terrain-Displacement: {n} von {} Maps geladen (bis {:.0} m)", disp.present.len(), view.0);
                    self.disp_present = disp.present;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.disp_rx = None,
            }
        }
        if let Some(rx) = &self.ground_rx {
            match rx.try_recv() {
                Ok(r) => {
                    self.ground_rx = None;
                    let doc = self.ground_file.and_then(|id| map.plane(id)).map(plane_values);
                    match doc.map(Ok).unwrap_or(r) {
                        Ok((size, data)) => {
                            renderer.set_terrain_ground_map(device, queue, Some((size, &data)));
                            tracing::info!("Feldboden: Ground-Map {size}² geladen");
                            changed = true;
                        }
                        Err(e) => tracing::warn!("Feldboden: {e} – nicht dargestellt"),
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.ground_rx = None,
            }
        }
        if let Some(rx) = &self.weights_rx {
            match rx.try_recv() {
                Ok(Ok(r)) => {
                    let p = map.terrain_weights().unwrap_or(&r.packed);
                    let slots = p.stats.max_layers_per_texel().clamp(1, terrain::weights::SLOTS) as u32;
                    renderer.set_terrain_weights(
                        device,
                        queue,
                        &TerrainWeightsRef { width: p.width as u32, height: p.height as u32, indices: &p.indices, weights: &p.weights, slots },
                    );
                    for (name, why) in &r.missing {
                        tracing::warn!("Terrain-Layer {name}: Weight-Map fehlt ({why}) – Layer trägt nichts bei");
                    }
                    log_stats(layers, &r);
                    // Terrain-Pinsel bearbeitet die Weights im Dokument (Undo, Speichern)
                    if map.terrain_weights().is_none() {
                        map.attach_terrain_weights(r.packed);
                    }
                    self.weights_rx = None;
                    changed = true;
                }
                Ok(Err(e)) => {
                    tracing::warn!("Terrain-Weights: {e} – Terrain bleibt einfarbig");
                    self.weights_rx = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.weights_rx = None,
            }
        }
        if self.upload_weights && self.weights_rx.is_none() {
            self.upload_weights = false;
            if let Some(p) = map.terrain_weights() {
                let slots = p.stats.max_layers_per_texel().clamp(1, terrain::weights::SLOTS) as u32;
                renderer.set_terrain_weights(
                    device,
                    queue,
                    &TerrainWeightsRef { width: p.width as u32, height: p.height as u32, indices: &p.indices, weights: &p.weights, slots },
                );
                changed = true;
            }
        }
        // Farbkarte fertig → hochladen (danach erneut prüfen, ob sich Farben inzwischen geändert haben)
        if let Some(rx) = &self.color_rx {
            match rx.try_recv() {
                Ok((data, ms)) => {
                    let width = data.width;
                    renderer.set_terrain_color_map(device, queue, &data);
                    self.color_mips = Some(ColorMips::new(data));
                    self.color_rx = None;
                    changed = true;
                    if !self.reported {
                        self.reported = true;
                        tracing::info!(
                            success = true,
                            "Terrain-Texturen bereit nach {:.2} s (Farbkarte {}² in {ms:.0} ms)",
                            self.started.map_or(0.0, |t| t.elapsed().as_secs_f32()),
                            width
                        );
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.color_rx = None,
            }
        }
        // Layer-Tabelle
        if textures_changed || changed || fallback != self.fallback {
            let descs = layer_descs(layers, tm, &self.disp_present);
            renderer.set_terrain_noise(noise_texture(layers, tm));
            renderer.set_terrain_layers(
                queue,
                &descs,
                (layers.lod_blend_start.unwrap_or(200.0), layers.lod_blend_end.unwrap_or(300.0)),
            );
            renderer.settings.terrain_fallback_layer = fallback as u32;
            let overlay_disp = self.disp_present.get(self.disp_base..).unwrap_or(&[]);
            if let Some((g, t)) = ground_descs(layers, tm, overlay_disp, self.disp_base as u32) {
                renderer.set_terrain_ground_layers(queue, &g, &t);
            }
            self.fallback = fallback;
            changed = true;
            // Farbkarte, sobald alle Diffuse Maps geladen (oder endgültig fehlend) sind
            if map.terrain_weights().is_some() && self.color_rx.is_none() && diffuse_settled(layers, tm) {
                let colors: Vec<[f32; 3]> = descs.iter().map(|d| d.color).collect();
                // Auch nachträglich entfernte Layer können Fallback-Texel erzeugen.
                let key = (fallback, colors.iter().map(|c| c.map(f32::to_bits)).collect());
                if self.color_key.as_ref() != Some(&key) {
                    self.color_key = Some(key);
                    self.colors.clone_from(&colors);
                    self.patches.clear();
                    let p = map.weight_snapshot().unwrap();
                    let (tx, rx) = channel();
                    let _ = std::thread::Builder::new().name("terrain-colormap".into()).spawn(move || {
                        let t = Instant::now();
                        let rgba = color_map(&p, &colors, fallback);
                        let data = TextureData::from_rgba8(p.width as u32, p.height as u32, rgba);
                        let _ = tx.send((data, t.elapsed().as_secs_f64() * 1e3));
                    });
                    self.color_rx = Some(rx);
                }
            }
        }
        // Änderungen während eines Hintergrundaufbaus erst auf dessen Ergebnis anwenden.
        if self.color_rx.is_none() && !self.patches.is_empty() {
            if let (Some(cache), Some(p)) = (&mut self.color_mips, map.terrain_weights()) {
                for rect in self.patches.drain(..) {
                    cache.patch(p, &self.colors, self.fallback, rect, |level, r, bytes| {
                        renderer.patch_terrain_color(queue, level, r, bytes);
                    });
                }
                changed = true;
            }
        }
        changed
    }
}

/// Nur ab Stufe 3 speichern (2048² → 341 KiB). Die feineren Stufen entstehen
/// jeweils lokal aus einem auf 8×8 ausgerichteten Ausschnitt der Weights.
struct ColorMips(Vec<Vec<u8>>);

impl ColorMips {
    const FIRST: usize = 3;

    fn new(data: TextureData) -> Self {
        Self(data.mips.into_iter().skip(Self::FIRST).collect())
    }

    fn patch(
        &mut self,
        p: &PackedWeights,
        colors: &[[f32; 3]],
        fallback: usize,
        [x, y, w, h]: [usize; 4],
        mut upload: impl FnMut(usize, [usize; 4], &[u8]),
    ) {
        let align = 1 << Self::FIRST;
        let (mut a, mut b) = (x / align * align, y / align * align);
        let mut r = (x + w).next_multiple_of(align).min(p.width) - a;
        let mut s = (y + h).next_multiple_of(align).min(p.height) - b;
        let mut bytes = Vec::with_capacity(r * s * 4);
        for j in b..b + s {
            for i in a..a + r {
                bytes.extend(terrain::weights::color_texel(p, colors, fallback, j * p.width + i));
            }
        }
        let (mut tw, mut th) = (p.width, p.height);
        for level in 0.. {
            upload(level, [a, b, r, s], &bytes);
            if tw == 1 && th == 1 {
                break;
            }
            let (src, stride, ox, oy) = if level >= Self::FIRST {
                let cache = &mut self.0[level - Self::FIRST];
                for j in 0..s {
                    let i = ((b + j) * tw + a) * 4;
                    cache[i..i + r * 4].copy_from_slice(&bytes[j * r * 4..(j + 1) * r * 4]);
                }
                (cache.as_slice(), tw, 0, 0)
            } else {
                (bytes.as_slice(), r, a, b)
            };
            let (nw, nh) = ((tw / 2).max(1), (th / 2).max(1));
            let (end_x, end_y) = ((a + r).div_ceil(2).min(nw), (b + s).div_ceil(2).min(nh));
            a /= 2;
            b /= 2;
            if a >= end_x || b >= end_y {
                break;
            }
            (r, s) = (end_x - a, end_y - b);
            let mut next = Vec::with_capacity(r * s * 4);
            for j in b..end_y {
                for i in a..end_x {
                    let sample = |dx: usize, dy: usize, c: usize| {
                        let x = (2 * i + dx).min(tw - 1) - ox;
                        let y = (2 * j + dy).min(th - 1) - oy;
                        src[(y * stride + x) * 4 + c] as u16
                    };
                    for c in 0..4 {
                        let sum = sample(0, 0, c) + sample(1, 0, c) + sample(0, 1, c) + sample(1, 1, c);
                        next.push(((sum + 2) / 4) as u8);
                    }
                }
            }
            bytes = next;
            (tw, th) = (nw, nh);
        }
    }
}

fn log_stats(layers: &TerrainLayers, r: &WeightsResult) {
    let s = &r.packed.stats;
    let pct = |v: u64| v as f64 * 100.0 / s.texels.max(1) as f64;
    let unused: Vec<&str> =
        s.coverage.iter().enumerate().filter(|(_, &c)| c == 0).filter_map(|(i, _)| layers.layers.get(i).map(|l| l.name.as_str())).collect();
    tracing::info!(
        "Terrain-Weights {}×{}: laden {:.0} ms, packen {:.0} ms; Summe 0 (→ Standard-Layer): {:.3} %, Summe 255: {:.3} %, \
         Summe < 255: {:.3} %, > 255: {:.3} %; max. {} Layer/Texel, abgeschnitten {}; ungenutzt: {}",
        r.packed.width,
        r.packed.height,
        r.load_ms,
        r.pack_ms,
        pct(s.zero_sum),
        pct(s.sum_hist[2]),
        pct(s.sum_hist[0] + s.sum_hist[1]),
        pct(s.sum_hist[3] + s.sum_hist[4]),
        s.max_layers_per_texel(),
        s.truncated,
        if unused.is_empty() { "–".to_string() } else { unused.join(", ") }
    );
    if !s.resampled.is_empty() {
        tracing::warn!("Terrain: {} Weight-Maps mit abweichender Größe skaliert", s.resampled.len());
    }
}

/// Lädt die Weight-Maps parallel und packt sie. Fehlende/defekte Dateien → Layer ohne Gewicht + Warnung.
pub fn load_and_pack(paths: &[(String, Option<PathBuf>)]) -> Result<WeightsResult, String> {
    let t = Instant::now();
    // Erst die größte lesbare Karte bestimmen, damit auch unterschiedlich
    // große Layer exakt wie beim vollständigen Packen skaliert werden.
    let mut sizes: Vec<_> = paths.par_iter().enumerate().filter_map(|(i, (_, path))| {
        let (w, h) = terrain::png_io::image_size(path.as_ref()?).ok()?;
        Some((u64::from(w) * u64::from(h), i))
    }).collect();
    sizes.sort_unstable();
    let (largest, grid) = sizes.into_iter().rev()
        .find_map(|(_, i)| Some((i, load_weight_file(paths[i].1.as_ref()?).ok()?)))
        .ok_or("keine Weight-Map vorhanden")?;
    let (w, h) = (grid.width, grid.height);
    let mut seed = Some(grid);
    let mut packer = WeightPacker::new(w, h, paths.len()).map_err(|e| e.to_string())?;
    let mut missing = Vec::new();
    let mut pack_ms = 0.0;
    // Maximal acht weitere Raster, bei großen Karten ca. 32 MiB pro Gruppe.
    let batch_size = ((32usize << 20) / (w * h)).clamp(1, 8);
    for (batch, chunk) in paths.chunks(batch_size).enumerate() {
        let first = batch * batch_size;
        let results: Vec<_> = chunk.par_iter().enumerate().map(|(i, (_, path))| {
            if first + i == largest { return Ok(None); }
            load_weight_file(path.as_deref().ok_or("keine Datei angegeben")?).map(Some)
        }).collect();
        let maps: Vec<_> = results.into_iter().enumerate().map(|(i, result)| match result {
            Ok(Some(g)) => Some(g),
            Ok(None) => seed.take(),
            Err(e) => { missing.push((chunk[i].0.clone(), e)); None }
        }).collect();
        let start = Instant::now();
        packer.push(&maps).map_err(|e| e.to_string())?;
        pack_ms += start.elapsed().as_secs_f64() * 1e3;
    }
    let packed = packer.finish().map_err(|e| e.to_string())?;
    let load_ms = t.elapsed().as_secs_f64() * 1e3 - pack_ms;
    missing.sort();
    Ok(WeightsResult { packed, load_ms, pack_ms, missing })
}

/// Weight-Map laden (8-bit grau; Pfad wie in `<File>`, ohne `.dds`-Ersatz).
fn load_weight_file(p: &Path) -> Result<Grid<u8>, String> {
    if p.is_file() {
        return terrain::png_io::load_weight(p).map_err(|e| format!("{}: {e}", p.display()));
    }
    Err(format!("{} nicht gefunden", p.display()))
}

/// Pfade aller Layertexturen mit Farbraum (Diffuse sRGB, Normal linear) + Noise-Map (linear). Die Height-Maps
/// der Grund-Layer braucht der Renderer nicht (Blend-Höhe ist das Diffuse-Alpha, GIANTS `texAlpha`), die der
/// Feldboden-Overlays schon (Parallax). Dazu die DistanceTextures des Feldbodens (sRGB).
pub fn layer_texture_keys(layers: &TerrainLayers) -> Vec<(PathBuf, bool)> {
    let overlays = if layers.ground.is_some() { &layers.overlays[..layers.overlays.len().min(render::MAX_GROUND_LAYERS)] } else { &[] };
    let distance = layers.ground.iter().flat_map(|g| g.distance_textures.iter().map(|d| (d.path.clone(), true)));
    let mut keys: Vec<(PathBuf, bool)> = layers
        .layers
        .iter()
        .take(render::MAX_TERRAIN_LAYERS)
        .flat_map(|l| [(l.detail.clone(), true), (l.normal.clone(), false)])
        .chain(std::iter::once((layers.noise.clone(), false)))
        .chain(overlays.iter().flat_map(|l| [(l.detail.clone(), true), (l.normal.clone(), false), (l.height.clone(), false)]))
        .chain(distance)
        .filter_map(|(p, srgb)| Some((p?, srgb)))
        .collect();
    let mut seen = std::collections::HashSet::new();
    keys.retain(|k| seen.insert(k.clone()));
    keys
}

/// Ground-Density-Map als u16-Werte (Kantenlänge, Werte zeilenweise).
fn load_ground_map(path: &Path) -> Result<(u32, Vec<u16>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let gdm = terrain::Gdm::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let data: Vec<u16> = match &gdm.image {
        terrain::GdmImage::U8(g) => g.data.iter().map(|&v| v as u16).collect(),
        terrain::GdmImage::U16(g) => g.data.clone(),
        terrain::GdmImage::U32(_) => return Err(format!("{}: mehr als 16 Kanäle", path.display())),
    };
    Ok((gdm.size() as u32, data))
}

/// Displacement-Maps laden (BC4/PNG → R-Kanal), auf [`DISPLACEMENT_SIZE`]² abtasten.
fn load_displacement(paths: &[Option<PathBuf>]) -> TerrainDisplacement {
    let s = DISPLACEMENT_SIZE as usize;
    let mut data = vec![128u8; s * s * paths.len()];
    let mut present = vec![false; paths.len()];
    for (i, p) in paths.iter().enumerate() {
        let Some(file) = p.as_deref().and_then(render::assets::resolve_texture_path) else { continue };
        let tex = match render::assets::load_texture(&file, &render::assets::LoadOptions { max_size: 256 }) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("Feldboden-Displacement {}: {e}", file.display());
                continue;
            }
        };
        let Ok(rgba) = tex.decode_level(0) else { continue };
        let (w, h) = (tex.width as usize, tex.height as usize);
        for y in 0..s {
            for x in 0..s {
                let (sx, sy) = (x * w / s, y * h / s);
                data[i * s * s + y * s + x] = rgba[(sy * w + sx) * 4];
            }
        }
        present[i] = true;
    }
    TerrainDisplacement { layers: paths.len() as u32, data, present }
}


/// Alle Werte einer (im Dokument geladenen) Plane als u16.
pub fn plane_values(img: &PlaneImage) -> (u32, Vec<u16>) {
    let (w, h) = (img.width(), img.height());
    let mut v = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            v.push(img.get(x, y) as u16);
        }
    }
    (w as u32, v)
}

/// Rechteck `[x, y, w, h]` einer Plane als u16 (für das Nachladen nach dem Malen).
pub fn plane_rect_values(img: &PlaneImage, [x0, y0, w, h]: [usize; 4]) -> Vec<u16> {
    let mut v = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            v.push(img.get(x, y) as u16);
        }
    }
    v
}

/// Feldboden-Layer und Wert-Tabellen (`None` ohne groundDetail-DetailLayer).
/// `disp`: Displacement geladen je Overlay, `disp_offset`: Array-Ebene des ersten Overlays.
pub fn ground_descs(layers: &TerrainLayers, tm: Option<&TextureManager>, disp: &[bool], disp_offset: u32) -> Option<(Vec<GroundLayerDesc>, GroundTables)> {
    let g = layers.ground.as_ref()?;
    let descs: Vec<GroundLayerDesc> = layers
        .overlays
        .iter()
        .take(render::MAX_GROUND_LAYERS)
        .enumerate()
        .map(|(i, l)| {
            let diffuse = loaded(tm, &l.detail, true);
            GroundLayerDesc {
                displacement: disp.get(i).copied().unwrap_or(false).then_some(disp_offset + i as u32),
                diffuse: diffuse.map(|d| d.0),
                normal: loaded(tm, &l.normal, false).map(|d| d.0),
                height: loaded(tm, &l.height, false).map(|d| d.0),
                unit_size: l.unit_size,
                blend_contrast: l.blend_contrast,
                noise_scale: l.noise_scale,
                depth: l.displacement_max_height,
                color: diffuse.and_then(|d| d.1).unwrap_or(GroundLayerDesc::default().color),
            }
        })
        .collect();
    let idx = |name: &str| layers.overlay_index(name).filter(|&i| i < descs.len());
    let mut t = GroundTables { distance: vec![None; render::GROUND_TYPE_VALUES * render::GROUND_SPRAY_VALUES], ..Default::default() };
    for (k, c) in t.channels.iter_mut().enumerate() {
        *c = g.channel(k);
    }
    for v in 1..render::GROUND_TYPE_VALUES as u32 {
        let Some(c) = layers.overlay_for_value(0, v) else { continue };
        let mut it = c.layers.iter().filter_map(|n| idx(n));
        if let Some(first) = it.next() {
            t.types[v as usize] = Some((first, it.next(), c.custom_layer.as_deref().and_then(idx)));
        }
    }
    for v in 1..render::GROUND_SPRAY_VALUES as u32 {
        t.sprays[v as usize] = layers.overlay_for_value(2, v).and_then(|c| c.layers.first()).and_then(|n| idx(n));
    }
    for ty in 0..render::GROUND_TYPE_VALUES as u32 {
        for s in 0..render::GROUND_SPRAY_VALUES as u32 {
            let p = g.distance_texture(ty, 0, s).cloned();
            t.distance[(ty * 8 + s) as usize] = loaded(tm, &p, true).map(|d| d.0);
        }
    }
    Some((descs, t))
}

/// Geladene Noise-Map des Terrains.
pub fn noise_texture(layers: &TerrainLayers, tm: Option<&TextureManager>) -> Option<render::TextureId> {
    loaded(tm, &layers.noise, false).map(|d| d.0)
}

/// Mittlere Farbe (linear) aus einem RGBA8-Vorschaubild (sRGB-Werte).
pub fn average_color(px: &[u8]) -> [f32; 3] {
    let n = (px.len() / 4).max(1) as f32;
    let mut acc = [0.0f32; 3];
    for c in px.chunks_exact(4) {
        for k in 0..3 {
            acc[k] += srgb_to_linear(c[k]);
        }
    }
    acc.map(|v| v / n)
}

fn loaded(tm: Option<&TextureManager>, path: &Option<PathBuf>, srgb: bool) -> Option<(render::TextureId, Option<[f32; 3]>)> {
    match tm?.get(path.as_ref()?, srgb)? {
        TexState::Loaded { id, info } => Some((*id, info.thumbnail.as_ref().map(|(_, _, px)| average_color(px)))),
        _ => None,
    }
}

/// Layer-Tabelle für den Renderer aus den geladenen Texturen; `disp`: Displacement geladen je Layer (= Array-Ebene).
pub fn layer_descs(layers: &TerrainLayers, tm: Option<&TextureManager>, disp: &[bool]) -> Vec<TerrainLayerDesc> {
    layers
        .layers
        .iter()
        .take(render::MAX_TERRAIN_LAYERS)
        .enumerate()
        .map(|(i, l)| {
            let diffuse = loaded(tm, &l.detail, true);
            TerrainLayerDesc {
                diffuse: diffuse.map(|d| d.0),
                normal: loaded(tm, &l.normal, false).map(|d| d.0),
                height: None,
                unit_size: l.unit_size,
                blend_contrast: l.blend_contrast,
                color: diffuse.and_then(|d| d.1).unwrap_or(TerrainLayerDesc::default().color),
                displacement: disp.get(i).copied().unwrap_or(false).then_some(i as u32),
                displacement_height: l.displacement_max_height,
            }
        })
        .collect()
}

/// Alle Diffuse Maps geladen oder endgültig fehlgeschlagen (Farbkarte kann gebaut werden).
fn diffuse_settled(layers: &TerrainLayers, tm: Option<&TextureManager>) -> bool {
    let Some(tm) = tm else { return true };
    layers.layers.iter().filter_map(|l| l.detail.as_ref()).all(|p| !matches!(tm.get(p, true), Some(TexState::Pending)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_weight_files_warn_and_fall_back() {
        let dir = std::env::temp_dir().join(format!("be-terrain-w-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        terrain::png_io::save_weight(dir.join("a_weight.png"), &Grid::from_vec(2, 2, vec![255, 0, 0, 0])).unwrap();
        std::fs::write(dir.join("broken_weight.png"), b"kein png").unwrap();
        let paths = vec![
            ("a".to_string(), Some(dir.join("a_weight.png"))),
            ("b".to_string(), Some(dir.join("b_weight.png"))),
            ("c".to_string(), None),
            ("d".to_string(), Some(dir.join("broken_weight.png"))),
        ];
        let r = load_and_pack(&paths).unwrap();
        assert_eq!(r.missing.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["b", "c", "d"]);
        assert_eq!(r.packed.stats.zero_sum, 3, "Texel ohne Gewicht → Standard-Layer");
        assert_eq!(r.packed.indices[1][0], terrain::weights::FALLBACK_INDEX);
        // keine einzige Map → Fehler (Terrain bleibt einfarbig)
        assert!(load_and_pack(&paths[1..3]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn color_patches_match_rebuild_through_last_mip() {
        let colors = [[0.1, 0.3, 0.2], [0.8, 0.4, 0.5]];
        for (w, h) in [(64, 32), (17, 13), (1, 8), (1, 1)] {
            let mut p = pack_weights(&[Some(Grid::from_vec(w, h, vec![255; w * h]))]).unwrap();
            let build = |p: &PackedWeights| TextureData::from_rgba8(w as u32, h as u32, color_map(p, &colors, 0));
            let mut gpu = build(&p);
            let mut cache = ColorMips::new(build(&p));
            for (x, y) in [(0, 0), (w / 2, h / 2), (w - 1, h - 1)] {
                p.indices[y * w + x][0] = 1;
                cache.patch(&p, &colors, 0, [x, y, 1, 1], |level, [a, b, r, s], bytes| {
                    let stride = gpu.mip_size(level).0 as usize;
                    for j in 0..s {
                        let i = ((b + j) * stride + a) * 4;
                        gpu.mips[level][i..i + r * 4].copy_from_slice(&bytes[j * r * 4..(j + 1) * r * 4]);
                    }
                });
                assert_eq!(gpu.mips, build(&p).mips);
            }
        }
    }

    #[test]
    #[ignore]
    fn color_patch_timing_2048() {
        let p = pack_weights(&[Some(Grid::from_vec(2048, 2048, vec![255; 2048 * 2048]))]).unwrap();
        let colors = [[0.1, 0.3, 0.2]];
        let mut cache = ColorMips::new(TextureData::from_rgba8(2048, 2048, color_map(&p, &colors, 0)));
        let start = Instant::now();
        for x in 0..100 {
            cache.patch(&p, &colors, 0, [x, 101, 40, 40], |_, _, bytes| {
                std::hint::black_box(bytes);
            });
        }
        eprintln!("Farbkarte 40×40 inkl. Mips: {:.3} ms", start.elapsed().as_secs_f64() * 10.0);
    }

    #[test]
    fn average_color_is_linear() {
        // Schwarz + Weiß → linear 0,5
        let c = average_color(&[0, 0, 0, 255, 255, 255, 255, 255]);
        assert!((c[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn layer_descs_without_textures_use_defaults() {
        let xml = r#"<i3D name="t"><Files><File fileId="1" filename="d.png"/><File fileId="2" filename="n.png"/></Files>
<Scene><TerrainTransformGroup name="t" nodeId="1"><Layers><Layer name="x" detailMapId="1" normalMapId="2" unitSize="3" blendContrast="0.4"/></Layers></TerrainTransformGroup></Scene></i3D>"#;
        let map = crate::render_sync::tests::doc(xml);
        let l = map.terrain_layers().unwrap();
        let keys = layer_texture_keys(&l);
        assert_eq!(keys.len(), 3, "Diffuse, Normal, Noise-Map");
        assert!(keys[0].1 && !keys[1].1 && !keys[2].1, "Diffuse sRGB, Normal/Noise linear");
        assert!(keys[2].0.ends_with("maps/textures/terrain/terrainNoise.png"));
        let d = layer_descs(&l, None, &[]);
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].diffuse, d[0].unit_size, d[0].blend_contrast), (None, 3.0, 0.4));
        assert!(diffuse_settled(&l, None));
    }

    /// mapUS: Layer + Weights wie in der App (Basegame nötig).
    #[test]
    fn map_us_weights_cover_map() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let l = map.terrain_layers().unwrap();
        if !l.layers[0].weight.as_ref().is_some_and(|w| w.exists()) {
            return;
        }
        let paths: Vec<_> = l.layers.iter().map(|x| (x.name.clone(), x.weight.clone())).collect();
        let r = load_and_pack(&paths).unwrap();
        assert!(r.missing.is_empty(), "{:?}", r.missing);
        assert_eq!(r.packed.stats.zero_sum, 0);
        let keys = layer_texture_keys(&l);
        // Diffuse + Normal je Layer + Noise-Map + Diffuse/Normal/Height je Overlay + 20 Distanz-Texturen, ohne Doppelte
        // (z. B. teilt rolledSeedbed die rollerLines-Texturen)
        let mut all: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        for x in &l.layers {
            all.extend([x.detail.clone(), x.normal.clone()].into_iter().flatten());
        }
        for x in &l.overlays {
            all.extend([x.detail.clone(), x.normal.clone(), x.height.clone()].into_iter().flatten());
        }
        all.extend(l.ground.as_ref().unwrap().distance_textures.iter().filter_map(|d| d.path.clone()));
        all.insert(l.noise.clone().unwrap());
        assert_eq!(keys.len(), all.len());
        assert!(keys.len() > 86 * 2 + 1 + 37 * 2, "Overlays + Distanz-Texturen dabei: {}", keys.len());
        let (g, t) = ground_descs(&l, None, &[], 0).unwrap();
        // Displacement-Maps: alle 37 vorhanden, Dämme mit großem Hub
        let paths: Vec<Option<PathBuf>> = l.overlays.iter().map(|o| o.displacement.clone()).collect();
        let d = load_displacement(&paths);
        assert!(d.present.iter().all(|p| *p), "{:?}", d.present);
        let s = (DISPLACEMENT_SIZE * DISPLACEMENT_SIZE) as usize;
        let ridge = l.overlay_index("ridge01").unwrap();
        let (lo, hi) = d.data[ridge * s..][..s].iter().fold((255u8, 0u8), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(lo < 64 && hi > 200, "ridge01 {lo}..{hi}");
        let g2 = ground_descs(&l, None, &d.present, 86).unwrap().0;
        assert_eq!(g2[0].displacement, Some(86), "Overlays hinter den 86 Grund-Layern");
        // Grund-Layer: alle 86 Displacement-Maps, forestRockRoots mit echtem Relief
        let base: Vec<Option<PathBuf>> = l.layers.iter().map(|x| x.displacement.clone()).collect();
        let bd = load_displacement(&base);
        assert!(bd.present.iter().all(|p| *p));
        let rr = l.index_of("forestRockRoots01").unwrap();
        let hi = bd.data[rr * s..][..s].iter().max().copied().unwrap();
        assert!(hi > 180, "forestRockRoots01 max {hi}");
        let descs = layer_descs(&l, None, &bd.present);
        assert_eq!((descs[rr].displacement, descs[rr].displacement_height), (Some(rr as u32), 0.25));
        assert_eq!(g.len(), 37);
        let plowed = |i: usize| l.overlays[i].name.as_str();
        let (a, b, c) = t.types[4].unwrap();
        assert_eq!((plowed(a), b.map(plowed), c.map(plowed)), ("plowed01", Some("plowed02"), Some("plowShare")));
        assert_eq!(plowed(t.sprays[3].unwrap()), "liquidManure");
        assert!(t.types[0].is_none() && t.sprays[7].is_none());
        assert_eq!(t.channels, [(0, 4), (4, 3), (7, 3), (10, 1)]);
        assert!((g[a].depth - 0.25).abs() < 1e-6 && (g[a].unit_size - 2.65).abs() < 1e-6);
        eprintln!("mapUS Weights: laden {:.0} ms, packen {:.0} ms", r.load_ms, r.pack_ms);
    }
}
