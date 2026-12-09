//! Materialtexturen der geöffneten Map: asynchrones Laden in Worker-Threads, Cache pro Datei
//! (Mehrfachnutzung), Upload mit Byte-Budget pro Frame, Materialtabelle für den Renderer.
//!
//! Ablauf: [`TextureManager::request_map`] stellt alle Texturen der Materialien in die Warteschlange
//! (Map ist sofort untexturiert sichtbar), die Worker lösen den Pfad auf (`.png` → `.dds`), laden bis zur
//! konfigurierten Maximalgröße und analysieren den Diffuse-Alpha-Kanal; [`TextureManager::pump`] lädt
//! fertige Texturen im UI-Thread hoch. [`material_desc`] baut daraus die Renderer-Materialien.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use render::assets::{self, LoadOptions, TexFormat, TextureData};
use render::{MaterialDesc, SceneRenderer, TextureCaps, TextureId};
use scene::{MapDocument, Material};

use crate::references::RefLibrary;

/// Standardfarbe ohne `diffuseColor` bzw. solange die Diffuse Map lädt (linear).
pub const DEFAULT_COLOR: [f32; 4] = [0.3, 0.3, 0.29, 1.0];
/// Werte ohne Gloss Map und ohne `specularColor` [H]: Glätte, Verdeckung, Metalligkeit.
pub const DEFAULT_SPECULAR: [f32; 3] = [0.25, 1.0, 0.0];
/// Kantenlänge der Vorschaubilder fürs Material-Fenster.
pub const THUMB_SIZE: u32 = 64;

/// Schlüssel: Datei (wie in `<File>` aufgelöst, vor `.png`→`.dds`) + Farbraum.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TexKey {
    pub path: PathBuf,
    /// Farbtextur (Diffuse/Emissive) → sRGB; Daten (Normal/Gloss) → linear.
    pub srgb: bool,
}

/// Infos zu einer geladenen Textur (Material-Fenster, Statistik).
#[derive(Clone, Debug)]
pub struct TexInfo {
    /// Tatsächlich geladene Datei (z. B. die `.dds` zur `.png`-Referenz).
    pub resolved: PathBuf,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub format: TexFormat,
    /// Auf der CPU dekomprimiert (keine BC-Unterstützung).
    pub cpu_decoded: bool,
    pub bytes: u64,
    /// Diffuse-Alpha enthält Werte < 0,5 (→ Alpha-Test) [H].
    pub alpha_used: bool,
    /// RGBA8-Vorschau (Breite, Höhe, Pixel).
    pub thumbnail: Option<(u32, u32, Arc<Vec<u8>>)>,
}

#[derive(Clone, Debug)]
pub enum TexState {
    Pending,
    Loaded { id: TextureId, info: TexInfo },
    /// Keine Datei gefunden (geprüfte Kandidaten).
    Missing(Vec<PathBuf>),
    Failed(String),
}

struct Job {
    key: TexKey,
    generation: u64,
    max_size: u32,
}

struct Done {
    key: TexKey,
    generation: u64,
    result: Result<(TextureData, TexInfo), TexState>,
}

/// Statistik für Konsole/Overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TexStats {
    pub requested: usize,
    pub loaded: usize,
    pub missing: usize,
    pub failed: usize,
    pub pending: usize,
    pub gpu_bytes: u64,
    /// Dauer von `request_map` bis zur letzten Textur (s).
    pub load_seconds: Option<f32>,
}

type Queue = Arc<(Mutex<VecDeque<Job>>, Condvar)>;

pub struct TextureManager {
    caps: TextureCaps,
    opts: LoadOptions,
    entries: HashMap<TexKey, TexState>,
    queue: Queue,
    results: Receiver<Done>,
    generation: Arc<AtomicU64>,
    warned: HashSet<PathBuf>,
    started: Option<Instant>,
    load_seconds: Option<f32>,
    /// Upload-Budget pro Frame (Bytes).
    pub upload_budget: usize,
}

impl TextureManager {
    /// Startet die Worker. `notify` weckt die UI (Repaint), wenn Texturen fertig sind.
    pub fn new(caps: TextureCaps, max_size: u32, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let queue: Queue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        let (tx, results) = sync_channel::<Done>(32);
        let generation = Arc::new(AtomicU64::new(0));
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).clamp(1, 6);
        let opts = LoadOptions { max_size };
        for i in 0..workers {
            let (q, tx, notify, generation) = (queue.clone(), tx.clone(), notify.clone(), generation.clone());
            let bc = caps.bc;
            let _ = std::thread::Builder::new()
                .name(format!("texture-loader-{i}"))
                .spawn(move || worker(q, tx, notify, generation, bc));
        }
        Self {
            caps,
            opts,
            entries: HashMap::new(),
            queue,
            results,
            generation,
            warned: HashSet::new(),
            started: None,
            load_seconds: None,
            upload_budget: 96 << 20,
        }
    }

    /// Texturen der Map anfordern (bereits bekannte werden nicht neu geladen).
    pub fn request_map(&mut self, map: &MapDocument) {
        let keys: Vec<TexKey> = map
            .materials()
            .iter()
            .flat_map(|m| material_texture_files(m).into_iter().filter_map(|(fid, srgb)| Some(TexKey { path: map.file(fid)?.path.clone(), srgb })))
            .collect();
        self.request_keys(keys);
    }

    /// Texturen der Materialien aus Referenzdateien anfordern.
    pub fn request_refs(&mut self, refs: &RefLibrary) {
        let keys: Vec<TexKey> = refs
            .materials
            .iter()
            .flat_map(|rm| {
                material_texture_files(&rm.material)
                    .into_iter()
                    .filter_map(|(fid, srgb)| Some(TexKey { path: rm.files.get(&fid)?.clone(), srgb }))
            })
            .collect();
        self.request_keys(keys);
    }

    /// Einzelne Dateien anfordern (z. B. Terrain-Layertexturen): (Pfad, sRGB).
    pub fn request_paths(&mut self, paths: Vec<(PathBuf, bool)>) {
        self.request_keys(paths.into_iter().map(|(path, srgb)| TexKey { path, srgb }).collect());
    }

    fn request_keys(&mut self, keys: Vec<TexKey>) {
        if !self.caps.bindless {
            return;
        }
        let mut new = Vec::new();
        for key in keys {
            if !self.entries.contains_key(&key) {
                self.entries.insert(key.clone(), TexState::Pending);
                new.push(key);
            }
        }
        if new.is_empty() {
            return;
        }
        if self.started.is_none() || self.load_seconds.is_some() {
            self.started = Some(Instant::now());
            self.load_seconds = None;
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        let max_size = self.opts.max_size;
        q.extend(new.into_iter().map(|key| Job { key, generation, max_size }));
        cv.notify_all();
    }

    /// Alle Texturen freigeben (neue Map oder andere Maximalgröße).
    pub fn reset(&mut self, renderer: Option<&mut SceneRenderer>, max_size: Option<u32>) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.queue.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if let Some(r) = renderer {
            for s in self.entries.values() {
                if let TexState::Loaded { id, .. } = s {
                    r.release_texture(*id);
                }
            }
        }
        self.entries.clear();
        self.warned.clear();
        self.started = None;
        self.load_seconds = None;
        if let Some(m) = max_size {
            self.opts.max_size = m;
        }
    }

    /// Fertige Texturen hochladen (bis zum Byte-Budget). `true`, wenn sich Materialien ändern.
    pub fn pump(&mut self, device: &render::wgpu::Device, queue: &render::wgpu::Queue, renderer: &mut SceneRenderer) -> bool {
        let generation = self.generation.load(Ordering::SeqCst);
        let mut budget = self.upload_budget as i64;
        let mut changed = false;
        while budget > 0 {
            let done = match self.results.try_recv() {
                Ok(d) => d,
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            };
            if done.generation != generation || !self.entries.contains_key(&done.key) {
                continue;
            }
            let state = match done.result {
                Ok((data, info)) => {
                    budget -= data.byte_size() as i64;
                    let label = done.key.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    match renderer.upload_texture(device, queue, &data, done.key.srgb, &label) {
                        Ok(id) => TexState::Loaded { id, info },
                        Err(e) => {
                            tracing::warn!("Textur {}: {e}", done.key.path.display());
                            TexState::Failed(e)
                        }
                    }
                }
                Err(TexState::Missing(c)) => {
                    if self.warned.insert(done.key.path.clone()) {
                        tracing::warn!(
                            "Textur fehlt: {} (geprüft: {})",
                            done.key.path.display(),
                            c.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                        );
                    }
                    TexState::Missing(c)
                }
                Err(e) => {
                    if self.warned.insert(done.key.path.clone()) {
                        if let TexState::Failed(m) = &e {
                            tracing::warn!("Textur {} nicht ladbar: {m}", done.key.path.display());
                        }
                    }
                    e
                }
            };
            self.entries.insert(done.key, state);
            changed = true;
        }
        if changed && self.load_seconds.is_none() && self.pending() == 0 {
            let secs = self.started.map_or(0.0, |s| s.elapsed().as_secs_f32());
            self.load_seconds = Some(secs);
            let st = self.stats();
            tracing::info!(
                "Texturen geladen: {} Dateien in {:.2} s ({} fehlen, {} Fehler), {:.0} MB Grafikspeicher, max. {} px{}",
                st.loaded,
                secs,
                st.missing,
                st.failed,
                st.gpu_bytes as f64 / (1 << 20) as f64,
                self.opts.max_size,
                if self.caps.bc { "" } else { ", BC per CPU dekomprimiert" }
            );
        }
        changed
    }

    pub fn pending(&self) -> usize {
        self.entries.values().filter(|s| matches!(s, TexState::Pending)).count()
    }

    pub fn is_idle(&self) -> bool {
        self.pending() == 0
    }

    pub fn get(&self, path: &Path, srgb: bool) -> Option<&TexState> {
        self.entries.get(&TexKey { path: path.to_path_buf(), srgb })
    }

    pub fn stats(&self) -> TexStats {
        let mut s = TexStats { requested: self.entries.len(), load_seconds: self.load_seconds, ..Default::default() };
        for e in self.entries.values() {
            match e {
                TexState::Pending => s.pending += 1,
                TexState::Loaded { info, .. } => {
                    s.loaded += 1;
                    s.gpu_bytes += info.bytes;
                }
                TexState::Missing(_) => s.missing += 1,
                TexState::Failed(_) => s.failed += 1,
            }
        }
        s
    }

    fn loaded(&self, path: &Path, srgb: bool) -> Option<(TextureId, bool)> {
        match self.get(path, srgb)? {
            TexState::Loaded { id, info } => Some((*id, info.alpha_used)),
            _ => None,
        }
    }

    /// Materialtabelle für den Renderer: Index 0 = Standard, danach `map.materials()` in Reihenfolge, danach
    /// die Materialien der Referenzdateien ([`RefLibrary::materials`]).
    pub fn material_descs(&self, map: &MapDocument, refs: Option<&RefLibrary>) -> Vec<MaterialDesc> {
        let lookup = |fid: u32, srgb: bool| self.loaded(&map.file(fid)?.path, srgb);
        let mut out: Vec<MaterialDesc> = std::iter::once(MaterialDesc { color: DEFAULT_COLOR, ..Default::default() })
            .chain(map.materials().iter().map(|m| material_desc(m, &lookup)))
            .collect();
        for rm in refs.map_or(&[][..], |r| &r.materials[..]) {
            let lookup = |fid: u32, srgb: bool| self.loaded(rm.files.get(&fid)?, srgb);
            out.push(material_desc(&rm.material, &lookup));
        }
        out
    }
}

/// Texturdateien eines Materials mit Farbraum: Diffuse/Emissive sRGB, Normal/Gloss linear.
pub fn material_texture_files(m: &Material) -> Vec<(u32, bool)> {
    [(m.diffuse_file, true), (m.normal_file, false), (m.gloss_file, false), (m.emissive_file, true)]
        .into_iter()
        .filter_map(|(f, s)| f.map(|f| (f, s)))
        .collect()
}

/// Renderer-Material aus einem i3d-Material. `tex(fileId, srgb)` liefert geladene Texturen
/// (mit „Alpha genutzt“). Ohne geladene Diffuse Map gilt `diffuseColor` (sonst [`DEFAULT_COLOR`]).
pub fn material_desc(m: &Material, tex: &dyn Fn(u32, bool) -> Option<(TextureId, bool)>) -> MaterialDesc {
    let diffuse = m.diffuse_file.and_then(|f| tex(f, true));
    let [smoothness, occlusion, metallic] = m.specular_color.unwrap_or(DEFAULT_SPECULAR);
    MaterialDesc {
        color: m.diffuse_color.unwrap_or(DEFAULT_COLOR),
        smoothness,
        metallic,
        occlusion,
        bump_depth: m.bump_depth.unwrap_or(1.0),
        diffuse: diffuse.map(|d| d.0),
        normal: m.normal_file.and_then(|f| tex(f, false)).map(|t| t.0),
        gloss: m.gloss_file.and_then(|f| tex(f, false)).map(|t| t.0),
        emissive: m.emissive_file.and_then(|f| tex(f, true)).map(|t| t.0),
        blend: m.alpha_blending,
        alpha_test: diffuse.is_some_and(|d| d.1),
    }
}

fn worker(q: Queue, tx: SyncSender<Done>, notify: Arc<dyn Fn() + Send + Sync>, generation: Arc<AtomicU64>, bc: bool) {
    let (lock, cv) = &*q;
    loop {
        let job = {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(j) = g.pop_front() {
                    break j;
                }
                g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        if job.generation != generation.load(Ordering::SeqCst) {
            continue;
        }
        let result = load_one(&job.key, bc, job.max_size);
        if tx.send(Done { key: job.key, generation: job.generation, result }).is_err() {
            return;
        }
        notify();
    }
}

/// Lädt eine Textur (ohne GPU): Pfad auflösen, Mips begrenzen, ggf. dekomprimieren, Alpha/Vorschau.
pub fn load_one(key: &TexKey, bc: bool, max_size: u32) -> Result<(TextureData, TexInfo), TexState> {
    let Some(resolved) = assets::resolve_texture_path(&key.path) else {
        return Err(TexState::Missing(assets::texture_candidates(&key.path)));
    };
    let data = assets::load_texture(&resolved, &LoadOptions { max_size }).map_err(|e| TexState::Failed(e.to_string()))?;
    let alpha_used = key.srgb && data.alpha_info().is_some_and(|a| a.is_used());
    let thumbnail = thumbnail(&data);
    let cpu = render::textures::needs_cpu_decode(&data, bc);
    let data = if cpu { data.decompressed().map_err(|e| TexState::Failed(e.to_string()))? } else { data };
    let info = TexInfo {
        resolved,
        width: data.width,
        height: data.height,
        mips: data.mips.len() as u32,
        format: data.format,
        cpu_decoded: cpu,
        bytes: data.byte_size() as u64,
        alpha_used,
        thumbnail,
    };
    Ok((data, info))
}

fn thumbnail(data: &TextureData) -> Option<(u32, u32, Arc<Vec<u8>>)> {
    let level = (0..data.mips.len()).find(|&l| {
        let (w, h) = data.mip_size(l);
        w.max(h) <= THUMB_SIZE
    })?;
    let (w, h) = data.mip_size(level);
    data.decode_level(level).ok().map(|px| (w, h, Arc::new(px)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::doc;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="tex/a_diffuse.png"/>
    <File fileId="2" filename="tex/a_normal.png"/>
    <File fileId="3" filename="tex/a_specular.png"/>
  </Files>
  <Materials>
    <Material name="col" materialId="1" diffuseColor="1 0 0 1" specularColor="0.8 1 0.5"/>
    <Material name="tex" materialId="2" alphaBlending="true">
      <Texture fileId="1"/>
      <Normalmap fileId="2" bumpDepth="0.5"/>
      <Glossmap fileId="3"/>
    </Material>
  </Materials>
  <Scene/>
</i3D>"#;

    #[test]
    fn material_desc_mapping() {
        let map = doc(XML);
        let none = |_: u32, _: bool| None;
        let col = material_desc(map.material(1).unwrap(), &none);
        assert_eq!(col.color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!((col.smoothness, col.occlusion, col.metallic), (0.8, 1.0, 0.5), "specularColor = Glätte, AO, Metall [H]");
        assert!(!col.blend && col.diffuse.is_none());
        let m = map.material(2).unwrap();
        assert_eq!(material_texture_files(m), vec![(1, true), (2, false), (3, false)]);
        let t = material_desc(m, &none);
        assert_eq!(t.color, DEFAULT_COLOR, "ohne geladene Diffuse Map");
        assert_eq!(t.bump_depth, 0.5);
        assert!(t.blend);
        let loaded = |f: u32, srgb: bool| Some((TextureId(f * 10 + srgb as u32), true));
        let t = material_desc(m, &loaded);
        assert_eq!((t.diffuse, t.normal, t.gloss), (Some(TextureId(11)), Some(TextureId(20)), Some(TextureId(30))));
        assert!(t.alpha_test);
        assert_eq!(t.pass(), render::MaterialPass::Blend, "Blending hat Vorrang vor Alpha-Test");
    }

    #[test]
    fn load_one_resolves_dds_and_reports_missing() {
        let dir = std::env::temp_dir().join(format!("be-tex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 8x8 BC1 mit Punch-Through-Alpha (c0 <= c1, alle Indizes 3) als .dds zur .png-Referenz
        let mut block = [0u8; 8];
        block[2..4].copy_from_slice(&0xffffu16.to_le_bytes());
        block[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        let data: Vec<u8> = std::iter::repeat_n(block, 4 + 1 + 1 + 1).flatten().collect();
        std::fs::write(dir.join("a_diffuse.dds"), assets::dds::build(8, 8, 4, b"DXT1", None, &data)).unwrap();
        let key = TexKey { path: dir.join("a_diffuse.png"), srgb: true };
        let (d, info) = load_one(&key, true, 4096).unwrap();
        assert_eq!(info.resolved, dir.join("a_diffuse.dds"));
        assert_eq!((d.width, d.mips.len(), d.format), (8, 4, TexFormat::Bc1));
        assert!(info.alpha_used && !info.cpu_decoded);
        assert!(info.thumbnail.is_some());
        // ohne BC-Unterstützung: RGBA8
        let (d, info) = load_one(&key, false, 4).unwrap();
        assert_eq!((d.width, d.format), (4, TexFormat::Rgba8));
        assert!(info.cpu_decoded);
        // fehlend
        match load_one(&TexKey { path: dir.join("x.png"), srgb: false }, true, 64) {
            Err(TexState::Missing(c)) => assert_eq!(c.len(), 2),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
