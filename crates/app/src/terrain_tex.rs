//! Terrain-Textur-Layer der geöffneten Map: Weight-Maps im Hintergrund laden und packen (Top-4 pro Texel),
//! Layer-Tabelle aus den geladenen Texturen bauen, Fern-Farbkarte erzeugen.
//!
//! Ablauf: [`TerrainTexState::start`] parst `<Layers>` und startet den Weight-Thread (Terrain ist bis dahin
//! einfarbig); die Detail-/Normal-/Height-Texturen lädt der [`TextureManager`] (Binding-Array, Cache).
//! [`TerrainTexState::pump`] lädt fertige Weights hoch, aktualisiert die Layer-Tabelle, sobald Texturen
//! ankommen, und erzeugt die Farbkarte (Layer-Mittelfarben aus den Vorschaubildern), wenn alle Diffuse Maps da sind.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use render::assets::TextureData;
use render::{SceneRenderer, TerrainLayerDesc, TerrainWeightsRef};
use scene::{MapDocument, TerrainLayers};
use terrain::weights::{color_map, pack_weights, srgb_to_linear, PackedWeights};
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
    packed: Option<Arc<PackedWeights>>,
    color_rx: Option<Receiver<(TextureData, f64)>>,
    /// Farbkarte gebaut für (Fallback-Layer, Layerfarben).
    color_key: Option<(usize, Vec<[u8; 3]>)>,
    started: Option<Instant>,
    /// Fallback-Layer, mit dem die Layer-Tabelle zuletzt gesetzt wurde.
    pub fallback: usize,
    reported: bool,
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
            let _ = tx.send(load_and_pack(&paths));
            notify();
        });
        tracing::info!("Terrain: {} Textur-Layer, {} CombinedLayer, {} OverlayLayer (noch nicht dargestellt)", layers.layers.len(), layers.combined.len(), layers.overlay_count);
        Self { layers: Some(layers), weights_rx: Some(rx), started: Some(Instant::now()), ..Default::default() }
    }

    /// Noch etwas zu tun (Weights oder Farbkarte im Bau)?
    pub fn busy(&self) -> bool {
        self.weights_rx.is_some() || self.color_rx.is_some()
    }

    /// Index des Fallback-Layers zum Konfigurationsnamen (leer = automatisch).
    pub fn fallback_index(&self, name: &str) -> usize {
        self.layers.as_ref().and_then(|l| l.fallback_by_name(name)).unwrap_or(0)
    }

    /// Fertige Weights hochladen, Layer-Tabelle aktualisieren (`textures_changed` = Texturen kamen an),
    /// Farbkarte bauen/hochladen. `true`, wenn sich am Bild etwas ändert.
    pub fn pump(
        &mut self,
        device: &render::wgpu::Device,
        queue: &render::wgpu::Queue,
        renderer: &mut SceneRenderer,
        tm: Option<&TextureManager>,
        fallback: usize,
        textures_changed: bool,
    ) -> bool {
        let Some(layers) = &self.layers else { return false };
        let mut changed = false;
        if let Some(rx) = &self.weights_rx {
            match rx.try_recv() {
                Ok(Ok(r)) => {
                    let p = &r.packed;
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
                    self.packed = Some(Arc::new(r.packed));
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
        // Farbkarte fertig → hochladen (danach erneut prüfen, ob sich Farben inzwischen geändert haben)
        if let Some(rx) = &self.color_rx {
            match rx.try_recv() {
                Ok((data, ms)) => {
                    renderer.set_terrain_color_map(device, queue, &data);
                    self.color_rx = None;
                    changed = true;
                    if !self.reported {
                        self.reported = true;
                        tracing::info!(
                            success = true,
                            "Terrain-Texturen bereit nach {:.2} s (Farbkarte {}² in {ms:.0} ms)",
                            self.started.map_or(0.0, |t| t.elapsed().as_secs_f32()),
                            data.width
                        );
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.color_rx = None,
            }
        }
        // Layer-Tabelle
        if textures_changed || changed || fallback != self.fallback {
            let descs = layer_descs(layers, tm);
            renderer.set_terrain_noise(noise_texture(layers, tm));
            renderer.set_terrain_layers(
                queue,
                &descs,
                (layers.lod_blend_start.unwrap_or(200.0), layers.lod_blend_end.unwrap_or(300.0)),
            );
            renderer.settings.terrain_fallback_layer = fallback as u32;
            self.fallback = fallback;
            changed = true;
            // Farbkarte, sobald alle Diffuse Maps geladen (oder endgültig fehlend) sind
            if let (Some(p), true) = (&self.packed, self.color_rx.is_none() && diffuse_settled(layers, tm)) {
                let colors: Vec<[f32; 3]> = descs.iter().map(|d| d.color).collect();
                let key_colors: Vec<[u8; 3]> = colors.iter().map(|c| c.map(|v| (v * 1000.0) as u8)).collect();
                // Fallback wirkt nur auf Texel mit Summe 0
                let key_fallback = if p.stats.zero_sum > 0 { fallback } else { 0 };
                let key = (key_fallback, key_colors);
                if self.color_key.as_ref() != Some(&key) {
                    self.color_key = Some(key);
                    let p = p.clone();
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
        changed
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
    let maps: Vec<Mutex<Option<Grid<u8>>>> = paths.iter().map(|_| Mutex::new(None)).collect();
    let missing = Mutex::new(Vec::new());
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((name, path)) = paths.get(i) else { break };
                let r = match path {
                    None => Err("keine Datei angegeben".to_string()),
                    Some(p) => load_weight_file(p),
                };
                match r {
                    Ok(g) => *maps[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(g),
                    Err(e) => missing.lock().unwrap_or_else(|e| e.into_inner()).push((name.clone(), e)),
                }
            });
        }
    });
    let maps: Vec<Option<Grid<u8>>> = maps.into_iter().map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect();
    let load_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let packed = pack_weights(&maps).map_err(|e| e.to_string())?;
    let mut missing = missing.into_inner().unwrap_or_else(|e| e.into_inner());
    missing.sort();
    Ok(WeightsResult { packed, load_ms, pack_ms: t.elapsed().as_secs_f64() * 1e3, missing })
}

/// Weight-Map laden (8-bit grau; Pfad wie in `<File>`, ohne `.dds`-Ersatz).
fn load_weight_file(p: &Path) -> Result<Grid<u8>, String> {
    if p.is_file() {
        return terrain::png_io::load_weight(p).map_err(|e| format!("{}: {e}", p.display()));
    }
    Err(format!("{} nicht gefunden", p.display()))
}

/// Pfade aller Layertexturen mit Farbraum (Diffuse sRGB, Normal linear) + Noise-Map (linear). Die Height-Maps
/// der Layer braucht der Renderer nicht: Blend-Höhe ist das Diffuse-Alpha (GIANTS `texAlpha`).
pub fn layer_texture_keys(layers: &TerrainLayers) -> Vec<(PathBuf, bool)> {
    layers
        .layers
        .iter()
        .take(render::MAX_TERRAIN_LAYERS)
        .flat_map(|l| [(l.detail.clone(), true), (l.normal.clone(), false)])
        .chain(std::iter::once((layers.noise.clone(), false)))
        .filter_map(|(p, srgb)| Some((p?, srgb)))
        .collect()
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

/// Layer-Tabelle für den Renderer aus den geladenen Texturen.
pub fn layer_descs(layers: &TerrainLayers, tm: Option<&TextureManager>) -> Vec<TerrainLayerDesc> {
    layers
        .layers
        .iter()
        .take(render::MAX_TERRAIN_LAYERS)
        .map(|l| {
            let diffuse = loaded(tm, &l.detail, true);
            TerrainLayerDesc {
                diffuse: diffuse.map(|d| d.0),
                normal: loaded(tm, &l.normal, false).map(|d| d.0),
                height: None,
                unit_size: l.unit_size,
                blend_contrast: l.blend_contrast,
                color: diffuse.and_then(|d| d.1).unwrap_or(TerrainLayerDesc::default().color),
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
        let d = layer_descs(&l, None);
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
        assert_eq!(layer_texture_keys(&l).len(), 86 * 2 + 1, "Diffuse + Normal je Layer + Noise-Map");
        eprintln!("mapUS Weights: laden {:.0} ms, packen {:.0} ms", r.load_ms, r.pack_ms);
    }
}
