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

use render::assets::shader_xml::{self, MaterialShaderInput, ResolvedShader, ShaderFamily, ShaderXml};
use render::assets::{self, LoadOptions, TexFormat, TextureData};
use render::material::{OceanMaterial, OceanParams, VertexPaint};
use render::{AlphaSource, BillboardParams, MaterialDesc, SceneRenderer, TextureCaps, TextureId};
use scene::{MapDocument, Material};

use crate::references::{tinted, RefLibrary};
use crate::texture_stream::{level_range, plan, steps, Item};

/// Standardfarbe ohne `diffuseColor` bzw. solange die Diffuse Map lädt (linear).
pub const DEFAULT_COLOR: [f32; 4] = [0.3, 0.3, 0.29, 1.0];
/// Werte ohne Gloss Map und ohne `specularColor` [H]: Glätte, Verdeckung, Metalligkeit.
pub const DEFAULT_SPECULAR: [f32; 3] = [0.25, 1.0, 0.0];
/// Kantenlänge der Vorschaubilder fürs Material-Fenster.
pub const THUMB_SIZE: u32 = 64;
/// Größe, aus der beim Streaming Alpha-Nutzung und Vorschau bestimmt werden (wie `TextureData::alpha_info`).
const ANALYSIS_SIZE: u32 = 256;
/// Shader-Maps bis zu dieser Kante bleiben immer vollständig.
const SHADER_TABLE_SIZE: u32 = 512;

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
    /// Originalgröße und Mip-Stufen der Datei, wenn die Auflösung gestreamt wird.
    pub native: Option<(u32, u32, u32)>,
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
    stream: Stream,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stream {
    /// Ganze Textur bis zur Maximalgröße.
    Off,
    /// Erstes Laden: kleine Version und Analyse.
    First,
    /// Größere Version nachladen (Stufe ab Originalgröße).
    Level(u32),
}

struct Done {
    key: TexKey,
    generation: u64,
    stream: Stream,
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

#[derive(Default)]
struct MaterialCache {
    shaders: Vec<Option<ShaderRender>>,
    descs: Vec<MaterialDesc>,
    users: HashMap<TexKey, Vec<u32>>,
    dirty: HashSet<u32>,
    refs: usize,
    reset: bool,
    /// Texturen je Slot (für `users`).
    keys: Vec<Vec<TexKey>>,
    /// Material und Dateien der Map-Slots beim letzten Übernehmen.
    sources: Vec<Option<(Material, Vec<Option<PathBuf>>)>>,
    /// Kacheln je Achse bei Impostor-Atlanten (Slot → Faktor für den Texturbedarf).
    grids: HashMap<u32, f32>,
    /// Texturen eigener Shader-Maps: UV-Skalierung im Shader unbekannt.
    shader_maps: HashSet<TexKey>,
}

impl MaterialCache {
    /// Leerer Cache mit dem Standardmaterial und Platz für die Materialien der Map.
    fn new(base: usize) -> Self {
        let descs = vec![MaterialDesc { color: DEFAULT_COLOR, ..Default::default() }; base];
        Self { shaders: vec![None; base], keys: vec![Vec::new(); base], sources: vec![None; base], descs, reset: true, ..Default::default() }
    }

    fn add(&mut self, material: &Material, shader: Option<ShaderRender>, file: impl Fn(u32) -> Option<PathBuf>, keys: &mut Vec<TexKey>) {
        self.shaders.push(None);
        self.descs.push(MaterialDesc::default());
        self.keys.push(Vec::new());
        self.set(self.descs.len() - 1, material, shader, file, keys);
    }

    /// Slot auf den Stand ohne Material zurücksetzen.
    fn clear(&mut self, slot: usize) {
        for key in std::mem::take(&mut self.keys[slot]) {
            if let Some(users) = self.users.get_mut(&key) {
                users.retain(|&s| s != slot as u32);
            }
        }
        self.grids.remove(&(slot as u32));
        self.shaders[slot] = None;
        self.dirty.insert(slot as u32);
    }

    fn set(&mut self, slot: usize, material: &Material, shader: Option<ShaderRender>, file: impl Fn(u32) -> Option<PathBuf>, keys: &mut Vec<TexKey>) {
        self.clear(slot);
        self.shaders[slot] = shader;
        let shader = self.shaders[slot].as_ref();
        let (index, slot) = (slot, slot as u32);
        if let Some(b) = shader.and_then(|s| s.billboard.as_ref()) {
            self.grids.insert(slot, b.grid);
        }
        let own = [material.diffuse_file, material.normal_file, material.gloss_file, material.emissive_file];
        for (src, srgb) in material_texture_sources(material, shader) {
            let from_shader = !matches!(src, TexSource::File(f) if own.contains(&Some(f)));
            let path = match src {
                TexSource::File(fid) => match file(fid) { Some(p) => p, None => continue },
                TexSource::Path(p) => p,
            };
            let key = TexKey { path, srgb };
            if from_shader {
                self.shader_maps.insert(key.clone());
            }
            self.users.entry(key.clone()).or_default().push(slot);
            self.keys[index].push(key.clone());
            keys.push(key);
        }
    }

    /// Verknüpfung einer gestreamten Textur mit ihren Materialien.
    fn link(&self, key: &TexKey, id: TextureId, pinned: bool, size: u32) -> Link {
        let shader_map = self.shader_maps.contains(key);
        let scale = if shader_map { 2.0 } else { 1.0 };
        let users = self.users.get(key).map_or(&[][..], Vec::as_slice);
        Link {
            key: key.clone(),
            id,
            users: users.iter().map(|m| (*m, scale * self.grids.get(m).copied().unwrap_or(1.0))).collect(),
            // Kleine Shader-Maps sind oft Nachschlagetabellen und müssen exakt bleiben.
            full: pinned || (shader_map && size <= SHADER_TABLE_SIZE),
        }
    }

    fn invalidate(&mut self, key: &TexKey) {
        if let Some(users) = self.users.get(key) {
            self.dirty.extend(users.iter().copied());
        }
    }
}

/// Was die Streaming-Planung je Textur braucht, ohne jedes Mal Pfade nachzuschlagen.
struct Link {
    key: TexKey,
    id: TextureId,
    /// (Material, Faktor auf dessen Bedarf)
    users: Vec<(u32, f32)>,
    /// Immer so scharf wie möglich.
    full: bool,
}

/// Mindestabstand zweier Planungen (s); Nachladen läuft dazwischen weiter.
const PLAN_INTERVAL: f64 = 0.15;

pub struct TextureManager {
    cache: MaterialCache,
    /// Farben der Config-Preview (materialId → `colorScale`). Danach [`Self::request_map`] aufrufen.
    pub tints: HashMap<u32, crate::presets::Finish>,
    pending: usize,
    caps: TextureCaps,
    opts: LoadOptions,
    entries: HashMap<TexKey, TexState>,
    queue: Queue,
    results: Mutex<Receiver<Done>>,
    generation: Arc<AtomicU64>,
    warned: HashSet<PathBuf>,
    started: Option<Instant>,
    load_seconds: Option<f32>,
    /// Upload-Budget pro Frame (Bytes).
    pub upload_budget: usize,
    shaders: ShaderCache,
    /// Streaming-Budget in Bytes (`None` = Streaming aus).
    budget: Option<u64>,
    /// Gestreamte Texturen und (gleicher Index) ihre Verknüpfungen.
    items: Vec<Item>,
    links: Vec<Link>,
    item_index: HashMap<TexKey, usize>,
    links_dirty: bool,
    /// Bytes nicht gestreamter Texturen (Stand der letzten Planung).
    fixed: u64,
    last_plan: f64,
    /// Nachladen/Verkleinern prüfen, spätestens zum Zeitpunkt `next_step`.
    step: bool,
    next_step: Option<f64>,
    /// Ohne Materialbezug angefordert (Terrain): immer so scharf wie möglich.
    pinned: HashSet<TexKey>,
    /// Letzter Bedarf je Material vom Renderer.
    demand: Option<Vec<f32>>,
    replan: bool,
    streaming_busy: bool,
}

impl TextureManager {
    pub fn requirements(&self, index: u32) -> Option<&crate::vertex_check::Requirements> {
        Some(&self.cache.shaders.get(index as usize)?.as_ref()?.requirements)
    }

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
            results: Mutex::new(results),
            generation,
            warned: HashSet::new(),
            started: None,
            load_seconds: None,
            upload_budget: 96 << 20,
            shaders: ShaderCache::default(),
            cache: MaterialCache::default(),
            tints: HashMap::new(),
            pending: 0,
            budget: None,
            items: Vec::new(),
            links: Vec::new(),
            item_index: HashMap::new(),
            links_dirty: false,
            fixed: 0,
            last_plan: f64::NEG_INFINITY,
            step: false,
            next_step: None,
            pinned: HashSet::new(),
            demand: None,
            replan: false,
            streaming_busy: false,
        }
    }

    /// Texture Streaming mit Budget in Bytes (`None` = aus). Ein-/Ausschalten wirkt auf danach angeforderte Texturen.
    pub fn set_streaming(&mut self, budget: Option<u64>) {
        self.replan |= self.budget != budget;
        self.budget = budget;
    }

    /// Texturen der Map anfordern (bereits bekannte werden nicht neu geladen). Übernimmt nur geänderte Materialien.
    /// `true`, wenn sich dabei Shader oder Texturen geändert haben, nicht nur Werte.
    pub fn request_map(&mut self, map: &MapDocument) -> bool {
        self.request_map_materials(map, |_| true)
    }

    pub(crate) fn request_map_materials(&mut self, map: &MapDocument, include: impl Fn(u32)->bool) -> bool {
        let data = |s: &str| map.resolve_path(s);
        let base = crate::render_sync::reference_material_base(map) as usize;
        if self.cache.sources.len() != base {
            self.cache = MaterialCache::new(base);
        }
        let mut structural = false;
        let mut keys = Vec::new();
        for slot in 1..base {
            if map.materials().get(slot - 1).is_some_and(|m| !include(m.material_id)) { continue; }
            let tint = map.materials().get(slot - 1).and_then(|m| self.tints.get(&m.material_id));
            let map_file = |id: u32| match tint.and_then(|t| t.file(id)) {
                Some(name) => Some((name.to_string(), data(name))),
                None => map.file(id).map(|f| (f.filename.clone(), f.path.clone())),
            };
            let path = |id: u32| map_file(id).map(|f| f.1);
            let source = map.materials().get(slot - 1).map(|m| {
                let m = tinted(m, tint);
                let files = m.textures.iter().map(|t| t.file_id).chain(m.custom_shader_file).map(path).collect::<Vec<_>>();
                (m, files)
            });
            let old = &self.cache.sources[slot];
            if old.as_ref().map(|(m, files)| (m, files)) == source.as_ref().map(|(m, files)| (&**m, files)) {
                continue;
            }
            structural |= match (old, &source) {
                (Some((a, a_files)), Some((b, b_files))) => {
                    a_files != b_files || a.custom_shader_variation != b.custom_shader_variation
                        || a.alpha_blending != b.alpha_blending || a.textures != b.textures
                        || a.custom_shader_file.is_some() != b.custom_shader_file.is_some()
                }
                _ => true,
            };
            match source {
                Some((m, files)) => {
                    let sr = self.shaders.material_shader(&m, &map_file).map(|ms| self.shaders.render(&ms, &data));
                    self.cache.set(slot, &m, sr, path, &mut keys);
                    self.cache.sources[slot] = Some((m.into_owned(), files));
                }
                None => {
                    self.cache.clear(slot);
                    self.cache.sources[slot] = None;
                }
            }
        }
        self.links_dirty |= structural;
        self.replan |= structural;
        self.request_keys(keys);
        structural
    }

    /// The reference library only appends materials during streaming.
    pub fn request_refs(&mut self, refs: &RefLibrary, data: &dyn Fn(&str) -> PathBuf) {
        if refs.materials.len() == self.cache.refs {
            return;
        }
        let mut keys = Vec::new();
        for rm in &refs.materials[self.cache.refs..] {
            let (m, sr) = self.ref_material(rm, data);
            self.cache.add(&m, sr, |id| rm.file(id, data), &mut keys);
        }
        self.cache.refs = refs.materials.len();
        self.links_dirty = true;
        self.replan = true;
        self.request_keys(keys);
    }

    fn ref_material<'a>(&self, rm: &'a crate::references::RefMaterial, data: &dyn Fn(&str) -> PathBuf) -> (std::borrow::Cow<'a, Material>, Option<ShaderRender>) {
        let file = |fid: u32| rm.file(fid, data).map(|p| (p.to_string_lossy().into_owned(), p));
        let m = tinted(&rm.material, rm.tint.as_ref());
        let sr = self.shaders.material_shader(&m, &file).map(|ms| self.shaders.render(&ms, data));
        (m, sr)
    }

    /// Geänderten Lack von Bauteilen übernehmen, siehe [`RefLibrary::attach`].
    pub fn retint_refs(&mut self, refs: &RefLibrary, changed: &[usize], data: &dyn Fn(&str) -> PathBuf) {
        let mut keys = Vec::new();
        let base = self.cache.sources.len();
        let known = self.cache.refs;
        for &i in changed.iter().filter(|&&i| i < known) {
            let rm = &refs.materials[i];
            let (m, sr) = self.ref_material(rm, data);
            self.cache.set(base + i, &m, sr, |id| rm.file(id, data), &mut keys);
        }
        self.request_keys(keys);
    }

    /// Einzelne Dateien anfordern (z. B. Terrain-Layertexturen): (Pfad, sRGB).
    pub fn request_paths(&mut self, paths: Vec<(PathBuf, bool)>) {
        let keys: Vec<TexKey> = paths.into_iter().map(|(path, srgb)| TexKey { path, srgb }).collect();
        self.pinned.extend(keys.iter().cloned());
        self.links_dirty = true;
        self.replan = true;
        self.request_keys(keys);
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
        self.pending += new.len();
        let generation = self.generation.load(Ordering::SeqCst);
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        let max_size = self.opts.max_size;
        let stream = if self.budget.is_some() { Stream::First } else { Stream::Off };
        q.extend(new.into_iter().map(|key| Job { key, generation, max_size, stream }));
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
        self.shaders = ShaderCache::default();
        self.cache = MaterialCache::default();
        self.entries.clear();
        self.items.clear();
        self.links.clear();
        self.item_index.clear();
        self.next_step = None;
        self.pinned.clear();
        self.demand = None;
        self.streaming_busy = false;
        self.pending = 0;
        self.warned.clear();
        self.started = None;
        self.load_seconds = None;
        if let Some(m) = max_size {
            self.opts.max_size = m;
        }
    }

    /// Fertige Texturen hochladen (bis zum Byte-Budget). `true`, wenn sich Materialien ändern.
    pub fn pump(&mut self, device: &render::wgpu::Device, queue: &render::wgpu::Queue, renderer: &mut SceneRenderer, interacting: bool) -> bool {
        let generation = self.generation.load(Ordering::SeqCst);
        let mut budget = self.upload_budget as i64;
        let mut changed = false;
        let start = Instant::now();
        // Bei Eingaben kurze Uploads, im Leerlauf weniger Zwischenbilder
        // und damit weniger Bindgruppen- und Materialupdates.
        let limit = std::time::Duration::from_millis(if interacting { 6 } else { 20 });
        while budget > 0 && (!changed || start.elapsed() < limit) {
            let done = match self.results.get_mut().unwrap().try_recv() {
                Ok(d) => d,
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            };
            if done.generation != generation || !self.entries.contains_key(&done.key) {
                continue;
            }
            if let Stream::Level(level) = done.stream {
                budget -= self.finish_level(done.key, level, done.result, device, queue, renderer) as i64;
                self.step = true;
                continue;
            }
            let state = match done.result {
                Ok((data, info)) => {
                    budget -= data.byte_size() as i64;
                    let label = done.key.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    match renderer.upload_texture(device, queue, &data, done.key.srgb, &label) {
                        Ok(id) => {
                            if let Some((w, h, mips)) = info.native {
                                let mut item = Item::new(w, h, mips, info.format, self.opts.max_size);
                                item.level = mips - info.mips;
                                item.target = item.level;
                                self.item_index.insert(done.key.clone(), self.items.len());
                                self.items.push(item);
                                self.links.push(self.cache.link(&done.key, id, self.pinned.contains(&done.key), w.max(h)));
                            }
                            self.replan = true;
                            TexState::Loaded { id, info }
                        }
                        Err(e) => {
                            tracing::warn!("{}", t!("Texture {}: {e}", done.key.path.display()));
                            TexState::Failed(e)
                        }
                    }
                }
                Err(TexState::Missing(c)) => {
                    if self.warned.insert(done.key.path.clone()) {
                        tracing::warn!(
                            "{}", t!("Texture missing: {} (checked: {})",
                            done.key.path.display(),
                            c.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                        ));
                    }
                    TexState::Missing(c)
                }
                Err(e) => {
                    if self.warned.insert(done.key.path.clone()) {
                        if let TexState::Failed(m) = &e {
                            tracing::warn!("{}", t!("Texture {} could not be loaded: {m}", done.key.path.display()));
                        }
                    }
                    e
                }
            };
            self.pending -= 1;
            self.cache.invalidate(&done.key);
            self.entries.insert(done.key, state);
            changed = true;
        }
        if changed && self.load_seconds.is_none() && self.pending() == 0 {
            let secs = self.started.map_or(0.0, |s| s.elapsed().as_secs_f32());
            self.load_seconds = Some(secs);
            let st = self.stats();
            tracing::info!(
                success = st.missing == 0 && st.failed == 0,
                "{}", t!("Textures loaded: {} files in {:.2} s ({} missing, {} errors), {:.0} MB graphics memory, max. {} px{}",
                st.loaded,
                secs,
                st.missing,
                st.failed,
                st.gpu_bytes as f64 / (1 << 20) as f64,
                self.opts.max_size,
                if self.caps.bc { "" } else { t!(", BC decompressed by CPU") }
            ));
        }
        changed
    }

    /// Nachgeladene Version einsetzen; Rückgabe: hochgeladene Bytes. Bei Fehlern bleibt die bisherige.
    fn finish_level(&mut self, key: TexKey, level: u32, result: Result<(TextureData, TexInfo), TexState>, device: &render::wgpu::Device, queue: &render::wgpu::Queue, renderer: &mut SceneRenderer) -> usize {
        let item = self.item_index.get(&key).and_then(|&i| self.items.get_mut(i));
        let (Some(item), Some(TexState::Loaded { id, info })) = (item, self.entries.get_mut(&key)) else { return 0 };
        item.loading = None;
        let label = key.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let replaced = result.map_err(|e| format!("{e:?}")).and_then(|(data, new)| {
            renderer.replace_texture(device, queue, *id, &data, key.srgb, &label)?;
            Ok((data.byte_size(), new))
        });
        match replaced {
            Ok((bytes, new)) => {
                item.level = level;
                (info.width, info.height, info.mips, info.bytes) = (new.width, new.height, new.mips, new.bytes);
                bytes
            }
            Err(e) => {
                tracing::warn!("{}", t!("Texture {} could not be loaded later: {e}", key.path.display()));
                item.top = item.level;
                self.replan = true;
                0
            }
        }
    }

    /// Texture Streaming: Bedarf übernehmen, planen, nachladen und verkleinern. Rückgabe: Sekunden bis zum nächsten
    /// nötigen Aufruf (`None` = nichts zu tun, bis Bedarf oder Texturen eintreffen).
    pub fn stream(&mut self, now: f64, device: &render::wgpu::Device, queue: &render::wgpu::Queue, renderer: &mut SceneRenderer) -> Option<f64> {
        let budget = self.budget?;
        if let Some(d) = renderer.take_texture_demand() {
            self.demand = Some(d);
            self.replan = true;
        }
        let demand = self.demand.as_ref()?;
        let plan_in = if self.replan { (self.last_plan + PLAN_INTERVAL - now).max(0.0) } else { f64::INFINITY };
        if plan_in <= 0.0 {
            self.replan = false;
            self.last_plan = now;
            if std::mem::take(&mut self.links_dirty) {
                for (l, i) in self.links.iter_mut().zip(&self.items) {
                    *l = self.cache.link(&l.key, l.id, self.pinned.contains(&l.key), i.width.max(i.height));
                }
            }
            for (l, i) in self.links.iter().zip(&mut self.items) {
                i.need = if l.full { f32::INFINITY } else { l.users.iter().map(|&(m, f)| demand.get(m as usize).copied().unwrap_or(0.0) * f).fold(0.0, f32::max) };
            }
            self.fixed = self.fixed_bytes();
            plan(&mut self.items, self.fixed, budget, now);
            self.step = true;
        }
        if !self.step && self.next_step.is_none_or(|t| now < t) {
            let wait = self.next_step.map_or(f64::INFINITY, |t| t - now).min(plan_in);
            return wait.is_finite().then_some(wait);
        }
        self.step = false;
        let s = steps(&self.items, self.fixed, budget, now);
        if !s.shrink.is_empty() {
            let list: Vec<(TextureId, u32)> = s.shrink.iter().map(|&(k, l)| (self.links[k].id, l - self.items[k].level)).collect();
            let done = renderer.shrink_textures(device, queue, &list);
            for (&(k, l), bytes) in s.shrink.iter().zip(done) {
                let item = &mut self.items[k];
                item.idle_since = None;
                let (Some(bytes), Some(TexState::Loaded { info, .. })) = (bytes, self.entries.get_mut(&self.links[k].key)) else {
                    item.floor = item.level; // Format lässt es nicht zu: nicht erneut versuchen
                    item.target = item.level;
                    continue;
                };
                let skip = l - item.level;
                (info.width, info.height, info.mips, info.bytes) = ((info.width >> skip).max(1), (info.height >> skip).max(1), info.mips - skip, bytes);
                item.level = l;
            }
        }
        if !s.load.is_empty() {
            let generation = self.generation.load(Ordering::SeqCst);
            let (lock, cv) = &*self.queue;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            for &(k, level) in &s.load {
                let item = &mut self.items[k];
                item.loading = Some(level);
                q.push_back(Job { key: self.links[k].key.clone(), generation, max_size: item.width.max(item.height) >> level, stream: Stream::Level(level) });
            }
            cv.notify_all();
        }
        // Laufende Ladevorgänge wecken die UI selbst.
        self.streaming_busy = self.items.iter().any(|i| i.loading.is_some());
        self.next_step = s.wait.map(|w| now + w);
        let wait = s.wait.unwrap_or(f64::INFINITY).min(plan_in);
        wait.is_finite().then_some(wait)
    }

    /// Geladene Texturen, die nicht gestreamt werden (PNG, Animationsdaten).
    fn fixed_bytes(&self) -> u64 {
        self.entries.iter().filter(|(k, _)| !self.item_index.contains_key(*k)).map(|(_, e)| if let TexState::Loaded { info, .. } = e { info.bytes } else { 0 }).sum()
    }

    /// Auch das Nachladen ist abgeschlossen.
    pub fn is_settled(&self) -> bool {
        self.is_idle() && !self.streaming_busy && (self.budget.is_none() || (self.demand.is_some() && !self.replan))
    }

    pub fn pending(&self) -> usize {
        self.pending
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

    pub fn sync_materials(&mut self, map: &MapDocument, refs: &RefLibrary, renderer: &mut SceneRenderer,
                          device: &render::wgpu::Device, queue: &render::wgpu::Queue) {
        self.shaders.history.lock().unwrap_or_else(|e|e.into_inner()).save();
        let mut dirty: Vec<_> = self.cache.dirty.drain().collect();
        dirty.sort_unstable();
        let base = crate::render_sync::reference_material_base(map) as usize;
        for &slot in &dirty {
            let i = slot as usize;
            let shader = self.cache.shaders[i].as_ref();
            let desc = if i < base {
                let Some(m) = i.checked_sub(1).and_then(|i| map.materials().get(i)) else {
                    self.cache.descs[i] = MaterialDesc { color: DEFAULT_COLOR, ..Default::default() };
                    continue;
                };
                let tint = self.tints.get(&m.material_id);
                material_desc(&tinted(m, tint), shader, &|src, srgb| match src {
                    TexSource::File(fid) => match tint.and_then(|t| t.file(*fid)) {
                        Some(name) => self.loaded(&map.resolve_path(name), srgb),
                        None => self.loaded(&map.file(*fid)?.path, srgb),
                    },
                    TexSource::Path(p) => self.loaded(p, srgb),
                })
            } else {
                let rm = &refs.materials[i - base];
                material_desc(&tinted(&rm.material, rm.tint.as_ref()), shader, &|src, srgb| match src {
                    TexSource::File(fid) => self.loaded(&rm.file(*fid, &|s| map.resolve_path(s))?, srgb),
                    TexSource::Path(p) => self.loaded(p, srgb),
                })
            };
            self.cache.descs[i] = desc;
        }
        if std::mem::take(&mut self.cache.reset) {
            renderer.set_materials(device, queue, &self.cache.descs);
        } else if !dirty.is_empty() {
            renderer.update_materials(device, queue, &self.cache.descs, &dirty);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Custom-Shader

mod shader_disk;
mod preload;
pub use preload::Preload;
#[cfg(test)]
mod catalog;
#[cfg(test)]
mod gallery;

/// Shader-XMLs, je Datei einmal geladen (klein, synchron beim ersten Zugriff).
#[derive(Default)]
pub struct ShaderCache {
    entries: Mutex<HashMap<PathBuf, Option<Arc<ShaderXml>>>>,
    history: Mutex<preload::History>,
    xml_hashes: Mutex<HashMap<PathBuf, render::shader_disk::Key>>,
    include_hashes: Mutex<HashMap<PathBuf, render::shader_disk::Key>>,
    programs: Mutex<HashMap<ProgramKey, Result<Arc<render::gsl::Program>, String>>>,
}

/// Shader-Datei, Variante, Defines, Material-Texturen und Custom-Maps ohne Datei (ungebunden).
type ProgramKey = (PathBuf, Option<String>, Vec<String>, render::gslc::MaterialInput, Vec<String>);

/// Custom-Shader eines Materials (Datei, Familie, XML und aufgelöste Parameter/Maps).
#[derive(Clone, Debug)]
pub struct MaterialShader {
    /// Wie in `<File filename>` (bzw. Pfad bei Referenzdateien).
    pub filename: String,
    pub path: PathBuf,
    pub family: ShaderFamily,
    /// `None`: Datei fehlt oder ist nicht lesbar.
    pub xml: Option<Arc<ShaderXml>>,
    pub resolved: Option<ResolvedShader>,
    /// Material-Texturen der i3d (Engine-Defines `ALBEDO_MAP`, `NORMAL_MAP`, … der GSL-Übersetzung).
    pub maps: render::gslc::MaterialInput,
}

/// Wie gut der Viewport einen Custom-Shader darstellt (Anzeige im Material-Fenster).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum GslStatus {
    /// Eigene Darstellung ohne Übersetzung ([`ShaderFamily`]).
    #[default]
    Native,
    /// Vollständig übersetzt.
    Full,
    /// Übersetzt, ohne die genannten Teile.
    Partial(Vec<String>),
    /// Standardvorschau, weil die Übersetzung nicht möglich ist.
    Failed(String),
}

/// Welche GSL-Übersetzung einen Shader darstellt (auch umbenannte Mod-Kopien).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GslKind {
    Placeable,
    /// Allgemeine Übersetzung (render::gslc).
    Generic,
}

fn gsl_kind(ms: &MaterialShader, xml: &ShaderXml) -> Option<GslKind> {
    let stem = ms.path.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let generic_family = ms.family == ShaderFamily::Generic;
    if stem == "placeableshader"
        || (generic_family && xml.parameter("placeableColorScale").is_some() && xml.variation("customAlphaBlend").is_some())
    {
        return Some(GslKind::Placeable);
    }
    // Terrain und Foliage haben eigene Renderer.
    let kind = xml.attributes.iter().find(|a| a.0 == "shaderType").map(|a| a.1.as_str());
    if matches!(kind, Some("FOLIAGE" | "TERRAIN" | "TERRAIN_DETAIL")) {
        return None;
    }
    // Alles ohne eigenen Renderpfad übersetzt der allgemeine Compiler, auch unbekannte Mod-Shader.
    (generic_family || ms.family == ShaderFamily::Puddle).then_some(GslKind::Generic)
}

impl ShaderCache {
    fn render(&self, ms: &MaterialShader, data: &dyn Fn(&str) -> PathBuf) -> ShaderRender {
        let mut out = shader_render(ms, data);
        let (Some(xml), Some(r)) = (&ms.xml, &ms.resolved) else { return out };
        let Some(kind) = gsl_kind(ms, xml).filter(|_| !out.hidden) else { return out };
        let resolve = |name: &str| {
            if name.starts_with('$') { data(name) } else { ms.path.parent().unwrap_or(Path::new("")).join(name) }
        };
        // Die Placeable-Übersetzung hängt nicht von den Material-Texturen ab.
        let maps = if kind == GslKind::Generic { ms.maps } else { Default::default() };
        let unbound: Vec<String> = if kind == GslKind::Generic {
            r.maps.iter().filter(|m| m.file_id.is_none() && m.default_filename.is_none()).map(|m| m.name.clone()).collect()
        } else {
            Vec::new()
        };
        let key = (ms.path.clone(), r.variation.clone(), r.config_defines.clone(), maps, unbound);
        let mut programs = self.programs.lock().unwrap_or_else(|e| e.into_inner());
        let program = programs.entry(key.clone()).or_insert_with(|| {
            let disk = shader_disk::BaseShader::open(self, ms, data, &key);
            let remember = |p:&render::gsl::Program| {
                if p.disk_key.is_some() {
                    self.history.lock().unwrap_or_else(|e|e.into_inner()).note(ms);
                }
            };
            if let Some(program) = disk.as_ref().and_then(|d| d.load(self, &resolve)) {
                remember(&program);
                return Ok(Arc::new(program));
            }
            let read = |name: &str| {
                let path = resolve(name);
                std::fs::read(&path).map(|bytes| {
                    if let Some(d) = &disk { d.include(name, &path, &bytes); }
                    shader_xml::decode_text(&bytes)
                })
                    .map_err(|e| format!("{}: {e}", path.display()))
            };
            let result = match kind {
                GslKind::Placeable => render::gsl::compile(xml, r, &read),
                GslKind::Generic => render::gslc::compile(xml, r, maps, &read),
            };
            result.map(|mut program| {
                if let Some(d) = disk { d.store(Arc::make_mut(&mut program)); }
                remember(&program);
                program
            }).map_err(|e| {
                tracing::warn!("{}", t!("{} [{}] GSL: {e} (default preview)", ms.path.display(), r.variation.as_deref().unwrap_or("base")));
                e
            })
        });
        out.status = match &*program {
            Ok(p) if p.omitted.is_empty() => GslStatus::Full,
            Ok(p) => GslStatus::Partial(p.omitted.clone()),
            Err(e) => GslStatus::Failed(e.clone()),
        };
        if let Ok(program) = program {
            let mut params = [[0.0; 4]; render::gslc::MAX_PARAMS];
            for (dst, name) in params.iter_mut().zip(&program.parameters) {
                *dst = r.slot_value(name);
            }
            let textures = program.maps.iter().map(|name| {
                let m = r.map(name)?;
                let src = m.file_id.map(TexSource::File).or_else(|| m.default_filename.as_deref().map(|f| TexSource::Path(resolve(f))))?;
                Some((src, m.srgb))
            }).collect::<Option<Vec<_>>>();
            if let Some(textures) = textures {
                out.gsl_program = Some(render::gsl::Binding { program: program.clone(), params, textures });
            }
        }
        out
    }

    /// Stand der Darstellung eines Materials (Programme sind zwischengespeichert).
    pub fn status(&self, ms: &MaterialShader, data: &dyn Fn(&str) -> PathBuf) -> GslStatus {
        self.render(ms, data).status
    }

    pub fn get(&self, path: &Path) -> Option<Arc<ShaderXml>> {
        let mut e = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        e.entry(path.to_path_buf())
            .or_insert_with(|| match std::fs::read(path).map_err(|e|e.to_string()).and_then(|bytes| {
                let xml = ShaderXml::from_bytes(&bytes).map_err(|e|e.to_string())?;
                if render::shader_disk::enabled() {
                    self.xml_hashes.lock().unwrap_or_else(|e|e.into_inner()).insert(path.to_owned(),render::shader_disk::digest(&bytes));
                }
                Ok(xml)
            }) {
                Ok(s) => Some(Arc::new(s)),
                Err(err) => {
                    tracing::warn!("Shader {}: {err}", path.display());
                    None
                }
            })
            .clone()
    }

    /// Shader eines Materials auflösen. `file(fileId)` → (Dateiname wie in der i3d, Pfad).
    pub fn material_shader(&self, m: &Material, file: &dyn Fn(u32) -> Option<(String, PathBuf)>) -> Option<MaterialShader> {
        let (filename, path) = file(m.custom_shader_file?)?;
        let xml = self.get(&path);
        let maps: Vec<(String, u32)> = m.custom_maps.iter().map(|c| (c.name.clone(), c.file_id)).collect();
        let resolved = xml.as_ref().map(|x| {
            shader_xml::resolve(
                x,
                &MaterialShaderInput {
                    variation: m.custom_shader_variation.as_deref(),
                    parameters: &m.custom_parameters,
                    custom_maps: &maps,
                    alpha_blending: m.alpha_blending,
                },
            )
        });
        let maps = render::gslc::MaterialInput {
            albedo: m.diffuse_file.is_some(),
            normal: m.normal_file.is_some(),
            gloss: m.gloss_file.is_some(),
            emissive: m.emissive_file.is_some(),
            refraction: m.refraction.filter(|_| m.alpha_blending).map(|r| [r.bump_scale.to_bits(), r.coefficient.to_bits()]),
        };
        Some(MaterialShader { family: ShaderFamily::from_filename(&filename), filename, path, xml, resolved, maps })
    }
}

/// Geladene Textur zu einer Quelle (mit „Alpha genutzt“), siehe [`material_desc`].
pub type TexLookup<'a> = dyn Fn(&TexSource, bool) -> Option<(TextureId, bool)> + 'a;

/// Textur eines Materials: `<File fileId>` oder ein Pfad (Default-Datei des Shaders, z. B. `default_alpha.png`).
#[derive(Clone, Debug, PartialEq)]
pub enum TexSource {
    File(u32),
    Path(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OceanShader {
    pub params: OceanParams,
    pub flow: Option<TexSource>,
}

/// Was der Renderer aus einem Custom-Shader auswertet (siehe `docs/format/shaders.md`).
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderRender {
    pub requirements: crate::vertex_check::Requirements,
    pub family: ShaderFamily,
    /// Maske für den Ausschnitt (`mMaskMap` bzw. `alphaMap`, linear).
    pub mask: Option<TexSource>,
    pub alpha_source: AlphaSource,
    /// Shader schneidet aus (`ALPHA_TESTED`: Baum-Shader; `ALPHA_MAP`).
    pub alpha_test: bool,
    pub alpha_threshold: f32,
    pub season_atlas: bool,
    pub backface_diffuse: [f32; 2],
    pub flip_backface_normal: bool,
    pub billboard: Option<BillboardParams>,
    /// Foliage-Billboard (`BILLBOARD_180`, fruitGrowthFoliageShader).
    pub foliage_billboard: bool,
    /// `PLANT_ROTATION`: `plantRotate` (Zufall ±x, fester Winkel y, rad) statt zufälliger Drehung.
    pub plant_rotation: Option<[f32; 2]>,
    pub vertex_paint: Option<VertexPaint<TexSource>>,
    /// Der Viewport zeigt trockenes Sommerwetter.
    pub hidden: bool,
    pub ocean: Option<OceanShader>,
    pub gsl_program: Option<render::gsl::Binding<TexSource>>,
    pub status: GslStatus,
}

/// Auswertung eines aufgelösten Custom-Shaders für den Renderer. `data(filename)` löst `$data`-Pfade auf.
pub fn shader_render(ms: &MaterialShader, data: &dyn Fn(&str) -> PathBuf) -> ShaderRender {
    let mut out = ShaderRender {
        family: ms.family,
        requirements: crate::vertex_check::Requirements::new(ms),
        mask: None,
        alpha_source: AlphaSource::Diffuse,
        alpha_test: false,
        alpha_threshold: 0.5,
        season_atlas: false,
        backface_diffuse: [0.0, 0.0],
        flip_backface_normal: false,
        billboard: None,
        foliage_billboard: false,
        plant_rotation: None,
        vertex_paint: None,
        // VS_END blendet bei cShared4 < 1 aus, bei Schnee und Eiszapfen gleichermaßen.
        hidden: ms.family == ShaderFamily::SnowHeap,
        gsl_program: None,
        status: GslStatus::Native,
        ocean: (ms.family == ShaderFamily::Ocean).then(OceanShader::default),
    };
    let Some(r) = &ms.resolved else { return out };
    let map_source = |name: &str| {
        let m = r.map(name)?;
        m.file_id.map(TexSource::File).or_else(|| m.default_filename.as_deref().map(|f| TexSource::Path(data(f))))
    };
    // Alpha aus der Maske: SEASONAL (Baum-Shader) vor ALPHA_MAP
    if matches!(ms.family, ShaderFamily::TreeBranch | ShaderFamily::BillboardOctahedron | ShaderFamily::FruitGrowthFoliage) && r.has_define("SEASONAL") {
        if let Some(src) = map_source("mMaskMap") {
            out.mask = Some(src);
            out.alpha_source = AlphaSource::SeasonalMask;
            out.season_atlas = true;
        }
    } else if ms.family == ShaderFamily::FruitGrowthFoliage {
        // ALPHA_MAP_TEXTURE alphaMap (CONFIG_DEFINES), Kanal x; ohne Custommap gilt default_alpha.png
        if let Some(src) = map_source("alphaMap") {
            out.mask = Some(src);
            out.alpha_source = AlphaSource::MaskRed;
        }
    } else if r.has_define("ALPHA_MAP") && (r.has_define("ALPHA_TESTED") || r.has_define("ALPHA_BLENDED")) {
        // Alpha-Quelle für Mesh-Pipelines mit Ausschnitt oder Blending. Die Projektion wertet Vertex Paint separat aus.
        if let Some(src) = map_source("alphaMap") {
            out.mask = Some(src);
            out.alpha_source = AlphaSource::MaskRed;
        }
    }
    // Ausschnitt, wo der Shader ALPHA_TESTED setzt (CONFIG_DEFINES, z. B. Baum-Shader: SEASONAL bzw. TREE,
    // placeableShader: ALPHA_MAP ohne Blending); sonst wirkt die Maske nur beim Alpha-Blending.
    out.alpha_test = r.has_define("ALPHA_TESTED");
    match ms.family {
        ShaderFamily::TreeBranch => {
            let b = r.value("backfaceDiffuseScale", [0.35, 0.0, 0.0, 0.0]);
            out.backface_diffuse = [b[0], b[1]];
            out.flip_backface_normal = r.value("isBackFaceNormalFlipped", [0.0; 4])[0] > 0.0;
        }
        ShaderFamily::BillboardOctahedron => {
            let c = r.value("aabbCenter", [0.0; 4]);
            let h = r.value("aabbHalfExtent", [1.0; 4]);
            let g = r.value("atlasGridSize", [8.0; 4]);
            out.billboard = Some(BillboardParams { center: [c[0], c[1], c[2]], half_extent: [h[0], h[1], h[2]], grid: g[0].round().clamp(2.0, 64.0) });
            // Schwelle alphaClamp (DO_ALPHA_MASK_FS)
            out.alpha_threshold = r.value("alphaClamp", [0.5; 4])[0];
            let b = r.value("backfaceDiffuseScale", [0.35, 1.0, 0.0, 0.0]);
            out.backface_diffuse = if r.has_define("TREE") { [b[0], b[1]] } else { [0.0, 1.0] };
        }
        ShaderFamily::FruitGrowthFoliage => {
            // Foliage-Geometrie wird immer ausgeschnitten (alphaForceMode="use", ALPHA_FS: alpha = gAlpha) [H]
            out.alpha_test = true;
            out.backface_diffuse = [
                r.value("translucencyAmount", [0.0; 4])[0],
                r.value("aoIntensity", [2.0, 0.5, 0.0, 0.0])[0],
            ];
            out.foliage_billboard = r.has_define("BILLBOARD_180");
            if r.has_define("PLANT_ROTATION") {
                let p = r.value("plantRotate", [0.4363, 1.57, 0.0, 0.0]);
                out.plant_rotation = Some([p[0], p[1]]);
            }
            // Foliage-Normalen zeigen nach oben (Halme, Blätter); Rückseiten nicht umdrehen, sonst werden sie schwarz
            out.flip_backface_normal = false;
        }
        ShaderFamily::VertexPaint => {
            if r.has_define("AUTUMN") && r.has_define("ALPHA_GRADIENT") {
                out.hidden = true;
                return out;
            }
            let [u, v, ..] = r.value("uvScale", [0.5; 4]);
            let [contrast, luminosity, ..] = r.value("contrastLuminiosity", [1.0, 0.0, 0.0, 0.0]);
            let gradient = r.has_define("ALPHA_GRADIENT");
            out.vertex_paint = Some(VertexPaint {
                diffuse: map_source("mBlendedDiffuse"),
                normal: map_source("mBlendedNormal"),
                noise: if gradient { map_source("mBlendedAlpha") } else { None },
                alpha: if r.has_define("ALPHA_MAP") { map_source("alphaMap") } else { None },
                uv_scale: [u, v],
                alpha_shift: r.value("alphaShift", [0.1; 4])[0].max(0.001),
                alpha_adjust: [contrast, luminosity],
                terrain_format: r.has_define("NORMAL_TERRAIN_FORMAT"),
            });
        }
        ShaderFamily::Puddle => {
            out.hidden = r.has_define("SURFACE_WETNESS_OPACITY") || r.has_define("SIMPLE_PUDDLE");
        }
        ShaderFamily::Ocean => {
            let d = OceanParams::default();
            let [x, y, scale] = d.bump_speed_scale;
            let [x, y, scale, _] = r.value("bumpSpeedScale", [x, y, scale, 0.0]);
            out.ocean = Some(OceanShader {
                params: OceanParams {
                    bump_speed_scale: [x, y, scale],
                    fog_color: r.value("underwaterFogColor", d.fog_color),
                    fog_depth: r.value("underwaterFogDepth", d.fog_depth),
                    wind_scale: r.value("windScale", [d.wind_scale; 4])[0],
                    wind_min: r.value("windStrengthMinClip", [d.wind_min; 4])[0],
                    depth_scale: r.value("depthScale", [d.depth_scale; 4])[0],
                    flow_scale_speed_distort: r.value("uvScaleSpeedDistort", d.flow_scale_speed_distort),
                    ssr_roughness: r.value("ssrRoughness", [d.ssr_roughness; 4])[0],
                    simple: r.has_define("WATER_SIMPLE"),
                    disable_ssr: r.has_define("DISABLE_SSR"),
                },
                flow: if r.has_define("FLOW_MAP") { map_source("flowMap") } else { None },
            });
        }
        ShaderFamily::SnowHeap | ShaderFamily::Generic | ShaderFamily::Standard => {}
    }
    out
}

/// Texturen eines Materials mit Farbraum: Diffuse/Emissive sRGB, Normal/Gloss/Masken linear.
pub fn material_texture_sources(m: &Material, shader: Option<&ShaderRender>) -> Vec<(TexSource, bool)> {
    let mut v: Vec<(TexSource, bool)> = [(m.diffuse_file, true), (m.normal_file, false), (m.gloss_file, false), (m.emissive_file, true)]
        .into_iter()
        .filter_map(|(f, s)| f.map(|f| (TexSource::File(f), s)))
        .collect();
    if let Some(mask) = shader.and_then(|s| s.mask.clone()) {
        v.push((mask, false));
    }
    if let Some(p) = shader.and_then(|s| s.vertex_paint.as_ref()) {
        v.extend([(p.diffuse.as_ref(), true), (p.normal.as_ref(), false), (p.noise.as_ref(), false), (p.alpha.as_ref(), false)]
            .into_iter()
            .filter_map(|(src, srgb)| src.map(|src| (src.clone(), srgb))));
    }
    if let Some(p) = shader.and_then(|s| s.gsl_program.as_ref()) {
        v.extend(p.textures.iter().cloned());
    }
    if let Some(flow) = shader.and_then(|s| s.ocean.as_ref()?.flow.clone()) {
        v.push((flow, false));
    }
    v
}

/// Renderer-Material aus einem i3d-Material (+ ausgewertetem Custom-Shader). `tex(quelle, srgb)` liefert geladene
/// Texturen (mit „Alpha genutzt“). Ohne geladene Diffuse Map gilt `diffuseColor` (sonst [`DEFAULT_COLOR`]).
pub fn material_desc(m: &Material, shader: Option<&ShaderRender>, tex: &TexLookup) -> MaterialDesc {
    let t = |f: Option<u32>, srgb: bool| f.and_then(|f| tex(&TexSource::File(f), srgb));
    let diffuse = t(m.diffuse_file, true);
    let [smoothness, occlusion, metallic] = match m.specular_color {
        // `0 0 0` schaltet im GE die Spiegelung ab, nicht das Umgebungslicht (Testszene T14a, Kugel 29).
        Some([0.0, 0.0, 0.0]) => [0.0, 1.0, 0.0],
        c => c.unwrap_or(DEFAULT_SPECULAR),
    };
    let mut d = MaterialDesc {
        color: m.diffuse_color.unwrap_or(DEFAULT_COLOR),
        smoothness,
        metallic,
        occlusion,
        bump_depth: m.bump_depth.unwrap_or(1.0),
        diffuse: diffuse.map(|d| d.0),
        normal: t(m.normal_file, false).map(|t| t.0),
        gloss: t(m.gloss_file, false).map(|t| t.0),
        emissive: t(m.emissive_file, true).map(|t| t.0),
        blend: m.alpha_blending,
        alpha_test: diffuse.is_some_and(|d| d.1),
        ..Default::default()
    };
    if let Some(s) = shader {
        d.family = s.family;
        // Reserviere die Variante schon vor dem Textur-Upload, damit jeder nachgeladene
        // Texturslot nur ein Puffer-Update benötigt.
        d.gsl_program = s.gsl_program.as_ref().map(|p| {
            let textures = p.textures.iter().map(|(src, srgb)| (tex(src, *srgb).map_or(TextureId(0),|t|t.0),*srgb)).collect();
            render::gsl::Binding { program: p.program.clone(), params: p.params, textures }
        });
        d.mask = s.mask.as_ref().and_then(|src| tex(src, false)).map(|t| t.0);
        d.alpha_source = s.alpha_source;
        // Ausschnitt: ALPHA_TESTED des Shaders oder die Diffuse-Alpha-Heuristik bei Diffuse als Alpha-Quelle.
        d.alpha_test = s.alpha_test || (d.alpha_test && s.alpha_source == AlphaSource::Diffuse);
        d.alpha_threshold = s.alpha_threshold;
        d.season_atlas = s.season_atlas;
        d.backface_diffuse = s.backface_diffuse;
        d.flip_backface_normal = s.flip_backface_normal;
        d.billboard = s.billboard;
        d.foliage_billboard = s.foliage_billboard;
        d.plant_rotation = s.plant_rotation;
        d.hidden = s.hidden;
        if let Some(o) = &s.ocean {
            d.ocean = Some(OceanMaterial {
                params: o.params,
                flow: o.flow.as_ref().and_then(|src| tex(src, false)).map(|t| t.0),
                refraction_scale: m.refraction.map_or(1.0, |r| r.coefficient),
                refraction_bump: m.refraction.map_or(0.01, |r| r.bump_scale),
                ssr: m.refraction.is_some_and(|r| r.ssr) && !o.params.disable_ssr && !o.params.simple,
            });
        }
        if let Some(p) = &s.vertex_paint {
            let get = |src: &Option<TexSource>, srgb| src.as_ref().and_then(|src| tex(src, srgb)).map(|t| t.0);
            d.vertex_paint = Some(VertexPaint {
                diffuse: get(&p.diffuse, true),
                normal: get(&p.normal, false),
                noise: get(&p.noise, false),
                alpha: get(&p.alpha, false),
                uv_scale: p.uv_scale,
                alpha_shift: p.alpha_shift,
                alpha_adjust: p.alpha_adjust,
                terrain_format: p.terrain_format,
            });
        }
    }
    d
}

// Shop-Szenen besitzen einen kurzlebigen Texturmanager. Auch wartende Threads beenden.
impl Drop for TextureManager {
    fn drop(&mut self) {
        let mut jobs = self.queue.0.lock().unwrap_or_else(|e| e.into_inner());
        self.generation.store(u64::MAX, Ordering::SeqCst);
        jobs.clear();
        self.queue.1.notify_all();
    }
}

fn worker(q: Queue, tx: SyncSender<Done>, notify: Arc<dyn Fn() + Send + Sync>, generation: Arc<AtomicU64>, bc: bool) {
    let (lock, cv) = &*q;
    loop {
        let job = {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if generation.load(Ordering::SeqCst) == u64::MAX { return; }
                if let Some(j) = g.pop_front() {
                    break j;
                }
                g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        if job.generation != generation.load(Ordering::SeqCst) {
            continue;
        }
        let result = crate::workers().install(|| load_one(&job.key, bc, job.max_size, job.stream));
        if tx.send(Done { key: job.key, generation: job.generation, stream: job.stream, result }).is_err() {
            return;
        }
        notify();
    }
}

/// Lädt eine Textur (ohne GPU): Pfad auflösen, Mips begrenzen, ggf. dekomprimieren, Alpha/Vorschau.
/// `stream`: nur die kleine Version bzw. eine bestimmte Stufe (Alpha/Vorschau kommen dann vom ersten Laden).
pub fn load_one(key: &TexKey, bc: bool, max_size: u32, stream: Stream) -> Result<(TextureData, TexInfo), TexState> {
    let Some(resolved) = assets::resolve_texture_path(&key.path) else {
        return Err(TexState::Missing(assets::texture_candidates(&key.path)));
    };
    let load = |max_size| assets::load_texture(&resolved, &LoadOptions { max_size }).map_err(|e| TexState::Failed(e.to_string()));
    let mut native = (stream != Stream::Off).then(|| assets::dds_mips(&resolved)).flatten();
    let mut data = load(if stream == Stream::First && native.is_some() { max_size.min(ANALYSIS_SIZE) } else { max_size })?;
    // Manche Dateien enthalten weniger Stufen, als der Kopf angibt: tatsächliche Anzahl verwenden.
    if let Some((w, h, mips)) = &mut native {
        let level = (0..*mips).find(|&l| (*w.max(h)) >> l == data.width.max(data.height)).unwrap_or(0);
        *mips = level + data.mips.len() as u32;
    }
    let (alpha_used, thumbnail) = if matches!(stream, Stream::Level(_)) {
        (false, None)
    } else {
        (key.srgb && data.alpha_info().is_some_and(|a| a.is_used()), thumbnail(&data))
    };
    if let (Stream::First, Some((w, h, mips))) = (stream, native) {
        let (top, floor) = level_range(w, h, mips, data.format.is_compressed(), max_size);
        if top == floor {
            native = None;
            data = load(max_size)?;
        } else {
            data.limit_size(w.max(h) >> floor);
        }
    }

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
        native,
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
    fn placeable_gsl_reload_and_fallback() {
        let dir = std::env::temp_dir().join(format!("betterge-gsl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("placeableShader.xml");
        let lib = dir.join("tint.gsl");
        let source = r#"<CustomShader version="5">
            <Parameters><Parameter name="amount" target="factor" type="float" group="base" defaultValue="0.5"/></Parameters>
            <LodLevel><CodeInjections>
            <CodeInjection position="LIB_FUNCTION"><![CDATA[#include "tint.gsl"]]></CodeInjection>
            <CodeInjection position="POST_DIFFUSE_COLOR_FS"><![CDATA[
                diffuseColor = tint(diffuseColor) * object.factor;
            ]]></CodeInjection>
            </CodeInjections></LodLevel></CustomShader>"#;
        std::fs::write(&path, source).unwrap();
        std::fs::write(&lib, "float3 tint(float3 c) { return c * 0.4; }").unwrap();
        let map = doc(XML);
        let mut m = map.material(1).unwrap().clone();
        m.custom_shader_file = Some(4);
        let render = |cache: &ShaderCache, m: &Material| {
            let ms = cache.material_shader(m, &|_| Some(("placeableShader.xml".into(), path.clone()))).unwrap();
            cache.render(&ms, &|_| panic!("Mod-Include muss relativ zum Shader aufgelöst werden")).gsl_program
        };
        let cache = ShaderCache::default();
        let a = render(&cache, &m).unwrap();
        assert_eq!(a.params[0][0], 0.5);
        m.custom_parameters.push(("amount".into(), "0.8".into()));
        let b = render(&cache, &m).unwrap();
        assert_eq!(b.params[0][0], 0.8);
        assert!(Arc::ptr_eq(&a.program, &b.program));
        std::fs::write(&lib, "float3 tint(float3 c) { return c * 0.9; }").unwrap();
        let reload = || render(&ShaderCache::default(), &m);
        let c = reload().unwrap();
        assert_ne!(b.program, c.program);
        std::fs::write(&path, source.replace("* object.factor", "+ object.factor")).unwrap();
        assert_ne!(c.program, reload().unwrap().program);
        std::fs::write(&path, source.replace("tint(", "unknownOperation(")).unwrap();
        assert!(reload().is_none());
        std::fs::remove_file(lib).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "isolierter Prozess mit eigenem Shader-Cache"]
    fn disk_cache_checks_sources_and_excludes_mods() {
        let dir = std::env::temp_dir().join(format!("betterge-disk-test-{}",std::process::id()));
        let root = dir.join("data/shaders");
        std::fs::create_dir_all(&root).unwrap();
        render::shader_disk::enable(dir.join("cache"), "test");
        let xml = root.join("placeableShader.xml");
        let lib = root.join("tint.gsl");
        let source = r#"<CustomShader version="5"><LodLevel><CodeInjections>
            <CodeInjection position="LIB_FUNCTION"><![CDATA[#include "tint.gsl"]]></CodeInjection>
            <CodeInjection position="POST_DIFFUSE_COLOR_FS"><![CDATA[diffuseColor = tint(diffuseColor);]]></CodeInjection>
            </CodeInjections></LodLevel></CustomShader>"#;
        std::fs::write(&xml,source).unwrap();
        std::fs::write(&lib,"float3 tint(float3 c) { return c * 0.4; }").unwrap();
        let mut m = doc(XML).material(1).unwrap().clone();
        m.custom_shader_file = Some(4);
        let load = |path:&Path| {
            let cache = ShaderCache::default();
            let ms = cache.material_shader(&m,&|_| Some(("placeableShader.xml".into(),path.into()))).unwrap();
            cache.render(&ms,&|s| { assert_eq!(s,"$data/shaders"); root.clone() }).gsl_program.unwrap().program
        };
        let original = load(&xml);
        assert!(original.disk_key.is_some());
        assert_eq!(load(&xml),original);
        assert!(render::shader_disk::report().contains("GSL new/loaded 1/1"));
        std::fs::write(&lib,"float3 tint(float3 c) { return c * 0.9; }").unwrap();
        let changed = load(&xml);
        assert_ne!(changed.disk_key,original.disk_key);
        std::fs::write(&xml,source.replace("version=\"5\"","version=\"6\"")).unwrap();
        assert_ne!(load(&xml).disk_key,changed.disk_key);
        let custom = dir.join("placeableShader.xml");
        std::fs::copy(&xml,&custom).unwrap();
        std::fs::copy(&lib,dir.join("tint.gsl")).unwrap();
        assert!(load(&custom).disk_key.is_none());
        std::fs::write(&xml,source.replace("tint.gsl","../../tint.gsl")).unwrap();
        assert!(load(&xml).disk_key.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn placeable_gsl_basegame() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let Ok(map) = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }) else { return };
        let path = map.resolve_path("$data/shaders/placeableShader.xml");
        if !path.is_file() { return }
        let xml = ShaderXml::load(&path).unwrap();
        let mut programs = Vec::new();
        let mut errors = Vec::new();
        for (variation, alpha_blending) in std::iter::once(None).chain(xml.variations.iter().map(|v| Some(v.name.as_str())))
            .flat_map(|v| [(v,false),(v,true)]) {
            let r = shader_xml::resolve(&xml, &MaterialShaderInput { variation, parameters: &[], custom_maps: &[], alpha_blending });
            let prog = match render::gsl::compile(&xml, &r, &|f| Ok(shader_xml::decode_text(&std::fs::read(map.resolve_path(f)).unwrap()))) {
                Ok(p) => p,
                Err(e) => { errors.push(format!("{variation:?}: {e}")); continue; }
            };
            for p in &r.parameters {
                assert!(prog.parameters.contains(&p.name), "{variation:?}: {}",p.name);
            }
            for m in &r.maps {
                assert!(m.name == "alphaMap" || prog.maps.contains(&m.name), "{variation:?}: {}",m.name);
            }
            if variation == Some("customAlphaBlend") {
                let ms = MaterialShader {
                    filename: "placeableShader.xml".into(), path: path.clone(), family: ShaderFamily::Generic,
                    xml: Some(Arc::new(xml.clone())), resolved: Some(r.clone()), maps: Default::default(),
                };
                let sr = ShaderCache::default().render(&ms, &|s| map.resolve_path(s));
                let binding = sr.gsl_program.as_ref().unwrap();
                assert_eq!(binding.textures.iter().map(|t| t.1).collect::<Vec<_>>(), [false, false, true, false]);
                let m = &map.materials()[0];
                assert!(material_desc(m, Some(&sr), &|_, _| None).gsl_program.unwrap().textures.iter().all(|t| t.0 == TextureId(0)));
                let d = material_desc(m, Some(&sr), &|_, srgb| Some((TextureId(if srgb { 7 } else { 8 }), false)));
                assert_eq!(d.gsl_program.unwrap().textures, [(TextureId(8), false), (TextureId(8), false), (TextureId(7), true), (TextureId(8), false)]);
            }
            assert_eq!(prog.parameters.iter().any(|s| s == "HSL"), r.has_define("HSL_COLOR"));
            if !programs.contains(&prog) { programs.push(prog); }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
        render::gsl::validate_programs(&programs).unwrap();
        let cache=ShaderCache::default();
        let file=|id| map.file(id).map(|f| (f.filename.clone(),f.path.clone()));
        let mut count=0;
        for m in map.materials() {
            if m.custom_shader_file.and_then(|id| map.file(id)).is_none_or(|f| f.path != path) { continue }
            let ms=cache.material_shader(m,&file).unwrap();
            let sr=cache.render(&ms,&|s| map.resolve_path(s));
            assert!(sr.gsl_program.is_some(), "Fallback für {}",m.name);
            count+=1;
        }
        assert!(count>0);
        eprintln!("{} Placeable-Varianten inkl. Basis, mit/ohne Blending, {} Programme, {count} mapUS-Materialien", xml.variations.len()+1, programs.len());
    }

    #[test]
    #[ignore = "benötigt FS25 und wgpu-Adapter"]
    fn placeable_gpu() {
        use render::{glam::Mat4, wgpu};
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let path = map.resolve_path("$data/shaders/placeableShader.xml");
        let xml = ShaderXml::load(&path).unwrap();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        eprintln!("Adapter: {:?}", adapter.get_info());
        let mut desc = wgpu::DeviceDescriptor::default();
        desc.required_features |= adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
        render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
        let mut renderer = SceneRenderer::new(&device, &queue, Default::default());
        let mut batch = render::GeometryBatch::default();
        batch.push_mesh(&[[-4.,0.,0.],[4.,0.,0.],[0.,6.,0.]],None,Some(&[[0.,0.],[1.,0.],[0.5,1.]]),Some(&[[1.,0.,0.,1.];3]),&[0,1,2],
            &[render::MeshPart { first_index:0,index_count:3,base_vertex:0 }]);
        renderer.set_geometry(&device,&queue,&batch);
        renderer.set_terrain(&device,&queue,Some(render::terrain::TerrainData::new(33,33,vec![0;1089],1.,1.,Mat4::IDENTITY)));
        let mut materials = vec![];
        let mut instances = vec![];
        let cache = ShaderCache::default();
        let mut uploaded = HashMap::new();
        for m in &xml.textures {
            let src = map.resolve_path(m.default_filename.as_ref().unwrap());
            let data = assets::load_texture(&assets::resolve_texture_path(&src).unwrap(), &LoadOptions{max_size:512}).unwrap();
            let id = renderer.upload_texture(&device,&queue,&data,m.is_srgb(),&m.name).unwrap();
            uploaded.insert(src,id);
        }
        let mut material = map.materials()[0].clone();
        material.diffuse_file=None;
        material.normal_file=None;
        material.emissive_file=None;
        material.gloss_file=None;
        material.alpha_blending=false;
        material.diffuse_color=Some([0.6,0.6,0.6,1.0]);
        material.custom_shader_file = Some(1);
        material.custom_maps.clear();
        material.custom_parameters.clear();
        for variation in std::iter::once(None).chain(xml.variations.iter().map(|v| Some(v.name.clone()))) {
            material.custom_shader_variation = variation;
            let ms = cache.material_shader(&material,&|_| Some(("placeableShader.xml".into(),path.clone()))).unwrap();
            let sr = cache.render(&ms,&|s| map.resolve_path(s));
            let d = material_desc(&material,Some(&sr),&|src,_| match src {
                TexSource::Path(p)=>Some((uploaded[p],false)), _=>None,
            });
            assert!(d.gsl_program.is_some(),"{:?}",material.custom_shader_variation);
            let mut inst = render::SceneInstance::new(render::MeshId(0),Mat4::IDENTITY);
            inst.material = materials.len() as u32;
            inst.double_sided = true;
            inst.casts_shadows = true;
            instances.push(inst);
            materials.push(d);
        }
        let mut target=render::target::RenderTarget::new(&device,[64,64],renderer.config().sample_count);
        let draw = |renderer: &mut SceneRenderer, target: &mut render::target::RenderTarget| {
            renderer.prepare(&device,&queue,&Default::default(),1.0);
            let mut encoder=device.create_command_encoder(&Default::default());
            renderer.render_shadows(&mut encoder);
            renderer.render(&device,&mut encoder,target);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Placeable-Test"), size:64*64*8,
                usage:wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation:false,
            });
            encoder.copy_texture_to_buffer(target.color_texture().as_image_copy(),
                wgpu::TexelCopyBufferInfo{buffer:&buffer,layout:wgpu::TexelCopyBufferLayout{
                    offset:0,bytes_per_row:Some(512),rows_per_image:None}},
                wgpu::Extent3d{width:64,height:64,depth_or_array_layers:1});
            queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read,|r|r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes=buffer.slice(..).get_mapped_range().to_vec();
            assert!(bytes.chunks_exact(2).all(|x|u16::from_le_bytes([x[0],x[1]]) & 0x7c00 != 0x7c00));
            bytes
        };
        // Regression: Shader-Neubau (~10 s mit FXC) darf den UI-Thread nicht blockieren.
        let t = std::time::Instant::now();
        renderer.set_materials(&device,&queue,&materials);
        assert!(t.elapsed().as_secs_f32() < 1.0, "set_materials blockiert {:.1} s", t.elapsed().as_secs_f32());
        assert!(renderer.shaders_pending());
        renderer.wait_for_shaders(&device,&queue);
        assert!(!renderer.shaders_pending());
        assert_eq!(renderer.rejected_gsl_programs(), 0);
        // Terrain-Programme dürfen nach dem Entfernen der Bindgruppe nur ohne Terrain zeichnen.
        renderer.set_scene_instances(&instances);
        renderer.set_terrain(&device, &queue, None);
        draw(&mut renderer, &mut target);
        renderer.wait_for_shaders(&device, &queue);
        assert_eq!(renderer.rejected_gsl_programs(), 0);
        draw(&mut renderer, &mut target);
        renderer.set_terrain(&device, &queue, Some(render::terrain::TerrainData::new(33,33,vec![0;1089],1.,1.,Mat4::IDENTITY)));
        assert!(!renderer.shaders_pending(), "Terrain-Pipelines erneut kompiliert");
        // Jede Variante einzeln zeichnen, damit kein vorheriges Dreieck die Fragmente verdeckt.
        for inst in &instances {
            renderer.set_scene_instances(std::slice::from_ref(inst));
            draw(&mut renderer,&mut target);
        }
        // UV0 statt des fehlenden UV1 muss die echte Vertex-Position verändern.
        let index = 1 + xml.variations.iter().position(|v| v.name == "vertexOffset").unwrap();
        let binding = materials[index].gsl_program.as_mut().unwrap();
        let offset = binding.program.parameters.iter().position(|n| n == "yOffset").unwrap();
        binding.params[offset][0] = 3.0;
        renderer.update_materials(&device, &queue, &materials, &[index as u32]);
        let mut inst = instances[index];
        renderer.set_scene_instances(&[inst]);
        let original = draw(&mut renderer, &mut target);
        inst.uv0_as_uv1 = true;
        renderer.set_scene_instances(&[inst]);
        let copied = draw(&mut renderer, &mut target);
        assert!(original.chunks_exact(8).zip(copied.chunks_exact(8)).filter(|(a,b)| a != b).count() > 10);
        renderer.settings.weather = [0.8,1.0,0.5,0.0];
        renderer.set_scene_instances(&instances);
        draw(&mut renderer,&mut target);
        renderer.settings.weather = [0.3,0.0,0.0,0.0];
        renderer.set_scene_instances(&instances[..1]);
        let before=draw(&mut renderer,&mut target);
        let binding=materials[0].gsl_program.as_mut().unwrap();
        let color=binding.program.parameters.iter().position(|n|n=="placeableColorScale").unwrap();
        binding.params[color]=[1.,0.,0.,1.];
        renderer.update_materials(&device, &queue, &materials, &[0]);
        let partial = draw(&mut renderer, &mut target);
        renderer.set_materials(&device,&queue,&materials);
        renderer.wait_for_shaders(&device,&queue);
        let after=draw(&mut renderer,&mut target);
        assert_eq!(partial, after, "partial material update matches a full upload");
        assert!(before.chunks_exact(8).zip(after.chunks_exact(8)).filter(|(a,b)|a!=b).count()>20);
    }

    /// Sweep: jedes vehicleShader-Material des Basegames erhält ein übersetztes Programm.
    #[test]
    #[ignore = "benötigt FS25"]
    fn vehicle_shader_basegame_sweep() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let shader = map.resolve_path("$data/shaders/vehicleShader.xml");
        let data = shader.parent().unwrap().parent().unwrap().to_path_buf();
        let xml = ShaderXml::load(&shader).unwrap();
        let read = |name: &str| {
            let path = if name.starts_with('$') { map.resolve_path(name) } else { shader.parent().unwrap().join(name) };
            std::fs::read(&path).map(|b| shader_xml::decode_text(&b)).map_err(|e| format!("{}: {e}", path.display()))
        };
        let mut files = Vec::new();
        let mut stack = vec![data.clone()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("i3d")) {
                    files.push(path);
                }
            }
        }
        files.sort();
        let mut programs: HashMap<_, Result<Arc<render::gsl::Program>, String>> = HashMap::new();
        let (mut materials, mut i3ds) = (0, 0);
        let mut failures: HashMap<String, usize> = HashMap::new();
        for f in &files {
            let Ok(text) = std::fs::read_to_string(f) else { continue };
            if !text.contains("vehicleShader") {
                continue;
            }
            let Ok(doc) = MapDocument::open_with(f, scene::OpenOptions { load_shapes: false, ..Default::default() }) else { continue };
            i3ds += 1;
            for m in doc.materials() {
                let Some(fid) = m.custom_shader_file else { continue };
                if !doc.file(fid).is_some_and(|x| x.filename.ends_with("vehicleShader.xml")) {
                    continue;
                }
                materials += 1;
                let maps: Vec<(String, u32)> = m.custom_maps.iter().map(|c| (c.name.clone(), c.file_id)).collect();
                let r = shader_xml::resolve(&xml, &MaterialShaderInput {
                    variation: m.custom_shader_variation.as_deref(),
                    parameters: &m.custom_parameters,
                    custom_maps: &maps,
                    alpha_blending: m.alpha_blending,
                });
                let input = render::gslc::MaterialInput {
                    albedo: m.diffuse_file.is_some(),
                    normal: m.normal_file.is_some(),
                    gloss: m.gloss_file.is_some(),
                    emissive: m.emissive_file.is_some(),
                    refraction: None,
                };
                let unbound: Vec<String> = r.maps.iter().filter(|x| x.file_id.is_none() && x.default_filename.is_none()).map(|x| x.name.clone()).collect();
                let key = (r.variation.clone(), r.config_defines.clone(), input, unbound);
                let result = programs.entry(key).or_insert_with(|| render::gslc::compile(&xml, &r, input, &read));
                if let Err(e) = result {
                    *failures.entry(format!("{} [{}]: {e}", f.display(), r.variation.as_deref().unwrap_or("base"))).or_default() += 1;
                }
            }
        }
        let ok: Vec<_> = programs.values().filter_map(|p| p.as_ref().ok().cloned()).collect();
        eprintln!("{i3ds} i3ds, {materials} Materialien, {} Programme ({} ohne Übersetzung)", programs.len(), programs.len() - ok.len());
        let mut f: Vec<_> = failures.into_iter().collect();
        f.sort();
        for (e, n) in &f {
            eprintln!("{n}× {e}");
        }
        render::gsl::validate_programs(&ok).unwrap();
        assert!(materials > 10_000);
        assert!(f.is_empty(), "alle Materialien werden übersetzt");
    }

    /// Alle vehicleShader-Varianten auf der GPU: Pipelines (Interpolatoren, UV2/UV3 als f16) und Parameterfluss
    /// (`colorScale`, Array-Parameter `lightIds` mit Lichtkachel aus UV1).
    #[test]
    #[ignore = "benötigt FS25 und wgpu-Adapter"]
    fn vehicle_gpu() {
        use render::{glam::Mat4, wgpu};
        if let Some(dir) = std::env::var_os("BETTERGE_TEST_SHADER_CACHE") {
            render::shader_disk::enable(dir.into(), "test");
        }
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let path = map.resolve_path("$data/shaders/vehicleShader.xml");
        let xml = ShaderXml::load(&path).unwrap();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let mut desc = wgpu::DeviceDescriptor::default();
        render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
        let mut renderer = SceneRenderer::new(&device, &queue, Default::default());
        let mut batch = render::GeometryBatch::default();
        batch.push_mesh(&[[-4.,0.,0.],[4.,0.,0.],[0.,6.,0.]],None,Some(&[[0.,0.],[1.,0.],[0.5,1.]]),Some(&[[1.,0.,0.,1.];3]),&[0,1,2],
            &[render::MeshPart { first_index:0,index_count:3,base_vertex:0 }]);
        for v in &mut batch.vertices {
            // Lichtkachel 0 (UV1 in GIANTS-Konvention 0,5/0,5), UV2/UV3 gesetzt
            v.uv1 = render::geometry::gpu_uv([0.5, 0.5]);
            v.uv23 = [0.25, 0.75, 0.5, 0.5].map(render::math::f16_bits);
        }
        renderer.set_geometry(&device,&queue,&batch);
        let cache = ShaderCache::default();
        let mut uploaded = HashMap::new();
        for m in xml.textures.iter().filter(|t| t.default_filename.is_some()) {
            let src = map.resolve_path(m.default_filename.as_ref().unwrap());
            let data = assets::load_texture(&assets::resolve_texture_path(&src).unwrap(), &LoadOptions{max_size:256}).unwrap();
            let id = renderer.upload_texture(&device,&queue,&data,m.is_srgb(),&m.name).unwrap();
            uploaded.insert(src,id);
        }
        let white = renderer.upload_texture(&device, &queue, &assets::TextureData::from_rgba8(4, 4, vec![200; 64]), true, "white").unwrap();
        let mut material = map.materials()[0].clone();
        material.alpha_blending = false;
        material.diffuse_color = Some([0.6,0.6,0.6,1.0]);
        material.custom_shader_file = Some(1);
        material.custom_maps.clear();
        material.custom_parameters.clear();
        let mut materials = vec![];
        let mut instances = vec![];
        let tex = |src: &TexSource, _: bool| match src {
            TexSource::Path(p) => Some((uploaded[p], false)),
            TexSource::File(_) => Some((white, false)),
        };
        // trackArray hat keine Default-Datei: ohne Custommap bleibt die Standardvorschau (Glieder fielen sonst in
        // den Ursprung), mit Custommap greift die Übersetzung.
        let mut track = map.materials().iter().flat_map(|m| m.custom_maps.iter()).next().unwrap().clone();
        track.name = "trackArray".into();
        track.file_id = 1;
        let only = std::env::var("VEHICLE_ONLY").ok();
        for variation in std::iter::once(None).chain(xml.variations.iter().map(|v| Some(v.name.clone()))) {
            if only.as_ref().is_some_and(|o| !o.split(',').any(|x| x == variation.as_deref().unwrap_or("base"))) {
                continue;
            }
            let uses_track = variation.as_deref().and_then(|v| xml.variation(v)).is_some_and(|v| v.groups.iter().any(|g| g == "track"));
            if uses_track {
                material.custom_shader_variation = variation.clone();
                material.custom_maps.clear();
                let ms = cache.material_shader(&material,&|_| Some(("vehicleShader.xml".into(),path.clone()))).unwrap();
                assert!(cache.render(&ms,&|s| map.resolve_path(s)).gsl_program.is_none(), "{variation:?} ohne trackArray");
                material.custom_maps = vec![track.clone()];
            } else if variation.as_deref() == Some("staticLight") {
                let mut lights = track.clone();
                lights.name = "lightsIntensity".into();
                material.custom_maps = vec![lights];
            } else {
                material.custom_maps.clear();
            }
            for with_maps in [false, true] {
                material.custom_shader_variation = variation.clone();
                material.diffuse_file = with_maps.then_some(1);
                material.normal_file = with_maps.then_some(1);
                material.gloss_file = with_maps.then_some(1);
                let ms = cache.material_shader(&material,&|_| Some(("vehicleShader.xml".into(),path.clone()))).unwrap();
                let sr = cache.render(&ms,&|s| map.resolve_path(s));
                let d = material_desc(&material,Some(&sr),&tex);
                assert!(d.gsl_program.as_ref().is_some_and(|p| p.program.is_generic()),"{:?}",material.custom_shader_variation);
                let mut inst = render::SceneInstance::new(render::MeshId(0),Mat4::IDENTITY);
                inst.material = materials.len() as u32;
                inst.double_sided = true;
                inst.casts_shadows = true;
                instances.push(inst);
                materials.push(d);
            }
        }
        let mut target=render::target::RenderTarget::new(&device,[64,64],renderer.config().sample_count);
        let draw = |renderer: &mut SceneRenderer, target: &mut render::target::RenderTarget| {
            renderer.prepare(&device,&queue,&Default::default(),1.0);
            let mut encoder=device.create_command_encoder(&Default::default());
            renderer.render_shadows(&mut encoder);
            renderer.render(&device,&mut encoder,target);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Vehicle-Test"), size:64*64*8,
                usage:wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation:false,
            });
            encoder.copy_texture_to_buffer(target.color_texture().as_image_copy(),
                wgpu::TexelCopyBufferInfo{buffer:&buffer,layout:wgpu::TexelCopyBufferLayout{
                    offset:0,bytes_per_row:Some(512),rows_per_image:None}},
                wgpu::Extent3d{width:64,height:64,depth_or_array_layers:1});
            queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read,|r|r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes=buffer.slice(..).get_mapped_range().to_vec();
            assert!(bytes.chunks_exact(2).all(|x|u16::from_le_bytes([x[0],x[1]]) & 0x7c00 != 0x7c00), "NaN/Inf im Bild");
            bytes
        };
        // Reproduzierbarer Vergleich mit demselben Mesh und wechselnden Programmen.
        if std::env::var_os("BETTERGE_SHADER_BENCH").is_some() {
            assert!(materials.len() >= 10);
            eprintln!("GPU {} {:?}", adapter.get_info().name, adapter.get_info().backend);
            for n in [8, 10, 8, 10] {
                let t = std::time::Instant::now();
                renderer.set_materials(&device, &queue, &materials[..n]);
                renderer.wait_for_shaders(&device, &queue);
                eprintln!("{n} Materialien: {:.2} ms", t.elapsed().as_secs_f64() * 1000.);
                assert_eq!(renderer.rejected_gsl_programs(), 0);
            }
            eprintln!("Shader cache {}", render::shader_disk::report());
            renderer.set_scene_instances(&instances[..10]);
            draw(&mut renderer, &mut target);
            let mut target = render::target::RenderTarget::new(&device, [640, 360], renderer.config().sample_count);
            for _ in 0..4 {
                let t = std::time::Instant::now();
                for _ in 0..60 {
                    renderer.prepare(&device, &queue, &Default::default(), 640. / 360.);
                    let mut encoder = device.create_command_encoder(&Default::default());
                    renderer.render_shadows(&mut encoder);
                    renderer.render(&device, &mut encoder, &mut target);
                    queue.submit([encoder.finish()]);
                }
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                eprintln!("640x360: {:.3} ms/Frame", t.elapsed().as_secs_f64() * 1000. / 60.);
            }
            return;
        }
        let t = std::time::Instant::now();
        renderer.set_materials(&device,&queue,&materials);
        renderer.wait_for_shaders(&device,&queue);
        eprintln!("Shader cache {}",render::shader_disk::report());
        eprintln!("{} Programme, Shader-Neubau {:.1} s ({:?})", materials.len(), t.elapsed().as_secs_f32(), adapter.get_info().backend);
        // Bug (Nutzer): unter DX12 lehnte FXC den Mesh-Shader ab („no storage type for block output“), Fahrzeuge
        // fielen auf die Standardvorschau zurück und das Log füllte sich mit Fehlern.
        assert_eq!(renderer.rejected_gsl_programs(), 0, "Treiber lehnt GSL-Programme ab");
        // Bilder für den Vergleich zweier Stände des Übersetzers (RGBA16F, 64×64 je Konfiguration hintereinander).
        let mut dump = Vec::new();
        for inst in &instances {
            renderer.set_scene_instances(std::slice::from_ref(inst));
            dump.extend(draw(&mut renderer,&mut target));
        }
        if let Some(file) = std::env::var_os("BETTERGE_DUMP") {
            std::fs::write(file, &dump).unwrap();
        }
        if only.is_some() {
            return;
        }
        let differs = |a: &[u8], b: &[u8]| a.chunks_exact(8).zip(b.chunks_exact(8)).filter(|(x, y)| x != y).count();
        // colorScale färbt die Grundfarbe
        renderer.set_scene_instances(&instances[..1]);
        let before = draw(&mut renderer, &mut target);
        let binding = materials[0].gsl_program.as_mut().unwrap();
        let slot = binding.program.parameters.iter().position(|n| n == "colorScale").unwrap();
        binding.params[slot] = [1.0, 0.0, 0.0, 0.0];
        renderer.update_materials(&device, &queue, &materials, &[0]);
        assert!(differs(&before, &draw(&mut renderer, &mut target)) > 20, "colorScale wirkt");
        // staticLight: lightIds[0].x schaltet Kachel 0 ein (Emissive aus lightsIntensity, hier weiß)
        let index = 2 * (1 + xml.variations.iter().position(|v| v.name == "staticLight").unwrap());
        renderer.set_scene_instances(&instances[index..index + 1]);
        let off = draw(&mut renderer, &mut target);
        let binding = materials[index].gsl_program.as_mut().unwrap();
        let slot = binding.program.parameters.iter().position(|n| n == "lightIds[0]").unwrap();
        binding.params[slot] = [4.0, 0.0, 0.0, 0.0];
        renderer.update_materials(&device, &queue, &materials, &[index as u32]);
        assert!(differs(&off, &draw(&mut renderer, &mut target)) > 20, "lightIds[0] schaltet das Licht ein");

        // Gemischte Instanzen desselben Meshes, auch während Placeable noch lädt.
        let vehicle_count = materials.len();
        let placeable = map.resolve_path("$data/shaders/placeableShader.xml");
        material.custom_shader_variation = None;
        material.custom_maps.clear();
        let ms = cache.material_shader(&material, &|_| Some(("placeableShader.xml".into(), placeable.clone()))).unwrap();
        let sr = cache.render(&ms, &|s| map.resolve_path(s));
        let d = material_desc(&material, Some(&sr), &|_, _| Some((white, false)));
        assert!(d.gsl_program.is_some());
        materials.push(d);
        let mut building = instances[0];
        building.material = vehicle_count as u32;
        renderer.set_scene_instances(&[instances[0], building, instances[index]]);
        renderer.update_materials(&device, &queue, &materials, &[building.material]);
        assert!(renderer.shaders_pending());
        draw(&mut renderer, &mut target);
        renderer.wait_for_shaders(&device, &queue);
        assert_eq!(renderer.rejected_gsl_programs(), 0);
        let mixed = draw(&mut renderer, &mut target);
        renderer.set_materials(&device, &queue, &materials[..vehicle_count]);
        assert!(!renderer.shaders_pending(), "Fahrzeugprogramme erneut kompiliert");
        renderer.set_materials(&device, &queue, &materials);
        assert!(!renderer.shaders_pending(), "Placeable erneut kompiliert");
        assert_eq!(mixed, draw(&mut renderer, &mut target));
    }

    /// Regression: mehr Instanzdaten als das Storage-Binding-Limit des Geräts (mapUS mit Referenzen: 138 MB
    /// bei 128 MB Standardlimit) dürfen nicht abstürzen.
    #[test]
    #[ignore = "benötigt wgpu-Adapter"]
    fn instances_above_binding_limit_gpu() {
        use render::{glam::Mat4, wgpu};
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        // bewusst Standardlimits (128 MB pro Storage-Binding)
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let limit = device.limits().max_storage_buffer_binding_size;
        let mut renderer = SceneRenderer::new(&device, &queue, Default::default());
        let mut batch = render::GeometryBatch::default();
        batch.push_mesh(&[[-1.,0.,0.],[1.,0.,0.],[0.,1.,0.]], None, None, None, &[0,1,2],
            &[render::MeshPart { first_index: 0, index_count: 3, base_vertex: 0 }]);
        renderer.set_geometry(&device, &queue, &batch);
        let count = (limit / std::mem::size_of::<render::Instance>() as u64 + 20_000) as usize;
        let inst = render::SceneInstance::new(render::MeshId(0), Mat4::from_translation(render::glam::Vec3::new(0., 0., -5.)));
        renderer.set_materials(&device, &queue, &[MaterialDesc::default()]);
        renderer.set_scene_instances(&[inst]);
        renderer.prepare(&device, &queue, &Default::default(), 0.0);
        let mut materials = vec![MaterialDesc::default(); 128];
        materials[0].color = [0.2, 0.3, 0.4, 1.0];
        renderer.update_materials(&device, &queue, &materials, &[0]);
        assert!(renderer.append_scene_instances(1, &vec![inst; count - 1]));
        let mut target = render::target::RenderTarget::new(&device, [64, 64], renderer.config().sample_count);
        renderer.prepare(&device, &queue, &Default::default(), 1.0);
        let mut encoder = device.create_command_encoder(&Default::default());
        renderer.render_shadows(&mut encoder);
        renderer.render(&device, &mut encoder, &mut target);
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }

    #[test]
    fn texture_updates_only_invalidate_users_in_the_right_color_space() {
        let map = doc(XML);
        let mut cache = MaterialCache::default();
        let mut keys = Vec::new();
        for id in [1, 2, 2] {
            cache.add(map.material(id).unwrap(), None, |fid| Some(PathBuf::from(fid.to_string())), &mut keys);
        }
        cache.dirty.clear();
        cache.invalidate(&TexKey { path: "1".into(), srgb: false });
        assert!(cache.dirty.is_empty());
        cache.invalidate(&TexKey { path: "1".into(), srgb: true });
        assert_eq!(cache.dirty, HashSet::from([1, 2]));
    }

    #[test]
    fn material_desc_mapping() {
        let map = doc(XML);
        let none = |_: &TexSource, _: bool| None;
        let col = material_desc(map.material(1).unwrap(), None, &none);
        assert_eq!(col.color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!((col.smoothness, col.occlusion, col.metallic), (0.8, 1.0, 0.5), "specularColor = Glätte, AO, Metall [H]");
        assert!(!col.blend && col.diffuse.is_none());
        let mut dull = map.material(1).unwrap().clone();
        dull.specular_color = Some([0.0; 3]);
        let dull = material_desc(&dull, None, &none);
        assert_eq!((dull.smoothness, dull.occlusion, dull.metallic), (0.0, 1.0, 0.0), "0 0 0 nimmt kein Umgebungslicht weg");
        let m = map.material(2).unwrap();
        assert_eq!(material_texture_sources(m, None), vec![(TexSource::File(1), true), (TexSource::File(2), false), (TexSource::File(3), false)]);
        let t = material_desc(m, None, &none);
        assert_eq!(t.color, DEFAULT_COLOR, "ohne geladene Diffuse Map");
        assert_eq!(t.bump_depth, 0.5);
        assert!(t.blend);
        let loaded = |f: &TexSource, srgb: bool| match f {
            TexSource::File(f) => Some((TextureId(f * 10 + srgb as u32), true)),
            TexSource::Path(_) => None,
        };
        let t = material_desc(m, None, &loaded);
        assert_eq!((t.diffuse, t.normal, t.gloss), (Some(TextureId(11)), Some(TextureId(20)), Some(TextureId(30))));
        assert!(t.alpha_test);
        assert_eq!(t.pass(), render::MaterialPass::Blend, "Blending hat Vorrang vor Alpha-Test");
    }

    #[test]
    fn projected_road_material_requests_its_marking_mask_and_asphalt() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let path = map.resolve_path("$data/maps/mapUS/textures/buildings/infrastructure/infrastucture.i3d");
        if !path.is_file() {
            return;
        }
        let roads = MapDocument::open_with(&path, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        for (name, mask, detail, normal) in [("roadSigns_mat", 5, 6, 7), ("mainRoadSecondary_01_mat", 12, 13, 14)] {
            let m = roads.materials().iter().find(|m| m.name == name).unwrap();
            let sr = shader_render_of(&roads, m);
            let sources = material_texture_sources(m, Some(&sr));
            assert!(sources.contains(&(TexSource::File(mask), false)), "{name}: separate line/edge mask");
            assert!(sources.contains(&(TexSource::File(detail), true)), "{name}: blended diffuse");
            assert!(sources.contains(&(TexSource::File(normal), false)), "{name}: blended normal");
        }
    }

    #[test]
    fn road_wetness_and_autumn_layers_are_hidden_in_dry_summer() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let path = map.resolve_path("$data/maps/mapUS/textures/buildings/infrastructure/decalsInfrastucture.i3d");
        if !path.is_file() {
            return;
        }
        let decals = MapDocument::open_with(&path, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        for name in ["roadWetness_mat", "roadsDebrisAutumn_mat"] {
            let material = decals.materials().iter().find(|m| m.name == name).unwrap();
            let shader = shader_render_of(&decals, material);
            let desc = material_desc(material, Some(&shader), &|_, _| None);
            assert_eq!(desc.pass(), render::MaterialPass::Hidden, "{name}");
        }
    }

    #[test]
    fn snow_heap_and_icicle_materials_are_hidden() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let cache = ShaderCache::default();
        let file = |id| map.file(id).map(|f| (f.filename.clone(), f.path.clone()));
        for (id, variation) in [(524, None), (359, Some("icicle"))] {
            let material = map.material(id).unwrap();
            assert_eq!(material.custom_shader_variation.as_deref(), variation);
            let shader = cache.material_shader(material, &file).unwrap();
            let render = shader_render(&shader, &|f| map.resolve_path(f));
            let desc = material_desc(material, Some(&render), &|_, _| None);
            assert_eq!(desc.pass(), render::MaterialPass::Hidden, "{}", material.name);
            if shader.path.is_file() {
                let resolved = shader.resolved.as_ref().expect("Basegame-Shader-XML muss lesbar sein");
                assert!(resolved.variation_known);
                assert_eq!(resolved.has_define("ICICLE"), variation.is_some());
                assert!(resolved.parameters.is_empty());
                let [sparkles] = resolved.maps.as_slice() else { panic!("genau eine Custom-Map erwartet") };
                assert_eq!(sparkles.name, "mSparklesNormal");
                assert!(!sparkles.srgb);
                assert_eq!(sparkles.default_filename.as_deref(), Some("$data/shared/sparkles_normal.png"));
            }
        }
    }

    #[test]
    fn ocean_materials_use_their_xml_parameters_and_water_pass() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let path = map.resolve_path("$data/maps/mapUS/textures/waterplanes.i3d");
        if !path.is_file() {
            return;
        }
        let planes = MapDocument::open_with(&path, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let lookup = |src: &TexSource, _: bool| match src {
            TexSource::File(id) => Some((TextureId(*id), false)),
            TexSource::Path(_) => None,
        };
        let material = planes.material(1).unwrap();
        let shader = shader_render_of(&planes, material);
        let desc = material_desc(material, Some(&shader), &lookup);
        assert_eq!(desc.pass(), render::MaterialPass::Water);
        assert_eq!(desc.normal, Some(TextureId(1)));
        let water = desc.ocean.unwrap();
        assert_eq!(water.params.fog_color, [0.09, 0.14, 0.11, 1.0]);
        assert_eq!(water.params.fog_depth, [2.4, 2.5, 1.3, 1.0]);
        assert_eq!(water.params.depth_scale, 0.4);
        assert_eq!(water.params.bump_speed_scale, OceanParams::default().bump_speed_scale);
        assert_eq!((water.refraction_bump, water.ssr, water.flow), (0.01, true, None));

        let flow = map.material(618).unwrap();
        let shader = shader_render_of(&map, flow);
        assert!(material_texture_sources(flow, Some(&shader)).contains(&(TexSource::File(2337), false)));
        let water = material_desc(flow, Some(&shader), &lookup).ocean.unwrap();
        assert_eq!(water.flow, Some(TextureId(2337)));
        assert_eq!(water.params.flow_scale_speed_distort, [0.25, 1.0, 0.75, 1.0]);
        let simple = shader_render_of(&planes, planes.material(3).unwrap());
        assert!(simple.ocean.unwrap().params.simple);
    }

    /// Für den Mesh-Pass entscheidet ALPHA_TESTED über den Ausschnitt.
    #[test]
    fn alpha_map_only_where_shader_cuts_out() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let Ok(map) = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }) else { return };
        if !map.resolve_path("$data/shaders/vertexPaintShader.xml").is_file() {
            return;
        }
        let vp = map.materials().iter().find(|m| m.name == "concreteDecal01_mat").unwrap();
        let sr = shader_render_of(&map, vp);
        assert_eq!((sr.mask.is_some(), sr.alpha_source, sr.alpha_test), (false, AlphaSource::Diffuse, false));
        let pl = map
            .materials()
            .iter()
            .find(|m| m.custom_shader_variation.as_deref() == Some("alphaMap") && !m.alpha_blending && !m.custom_maps.is_empty())
            .unwrap();
        let sr = shader_render_of(&map, pl);
        assert_eq!((sr.mask.is_some(), sr.alpha_source, sr.alpha_test), (true, AlphaSource::MaskRed, true), "{}", pl.name);
    }

    #[test]
    fn mask_alpha_source_disables_diffuse_heuristic() {
        let sr = ShaderRender {
            requirements: Default::default(),
            family: ShaderFamily::Generic,
            mask: Some(TexSource::File(9)),
            alpha_source: AlphaSource::MaskRed,
            alpha_test: false,
            alpha_threshold: 0.5,
            season_atlas: false,
            backface_diffuse: [0.0; 2],
            flip_backface_normal: false,
            billboard: None,
            foliage_billboard: false,
            plant_rotation: None,
            vertex_paint: None,
            hidden: false,
            ocean: None,
            gsl_program: None,
            status: GslStatus::Native,
        };
        let map = doc(XML);
        let m = map.material(2).unwrap();
        let loaded = |f: &TexSource, _: bool| match f {
            TexSource::File(f) => Some((TextureId(*f), true)),
            TexSource::Path(_) => None,
        };
        let mut nb = m.clone();
        nb.alpha_blending = false;
        let d = material_desc(&nb, Some(&sr), &loaded);
        assert_eq!(d.pass(), render::MaterialPass::Opaque);
        let d = material_desc(&nb, Some(&ShaderRender { alpha_test: true, ..sr.clone() }), &loaded);
        assert_eq!(d.pass(), render::MaterialPass::Cutout, "placeableShader alphaMap: ALPHA_TESTED");
        assert_eq!(d.mask, Some(TextureId(9)));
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
        let (d, info) = load_one(&key, true, 4096, Stream::Off).unwrap();
        assert_eq!(info.resolved, dir.join("a_diffuse.dds"));
        assert_eq!((d.width, d.mips.len(), d.format), (8, 4, TexFormat::Bc1));
        assert!(info.alpha_used && !info.cpu_decoded);
        assert!(info.thumbnail.is_some());
        // ohne BC-Unterstützung: RGBA8
        let (d, info) = load_one(&key, false, 4, Stream::Off).unwrap();
        assert_eq!((d.width, d.format), (4, TexFormat::Rgba8));
        assert!(info.cpu_decoded);
        // fehlend
        match load_one(&TexKey { path: dir.join("x.png"), srgb: false }, true, 64, Stream::Off) {
            Err(TexState::Missing(c)) => assert_eq!(c.len(), 2),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// BC1-DDS mit Mips; jede Stufe hat eine eigene Farbe (RGB565), `levels` Stufen liegen wirklich in der Datei.
    fn mip_dds(path: &Path, size: u32, levels: u32) {
        let total = size.ilog2() + 1;
        let data: Vec<u8> = (0..levels).flat_map(|l| {
            let c = (0x1000u16 * (l as u16 + 1)).to_le_bytes();
            std::iter::repeat_n([c[0], c[1], 0, 0, 0, 0, 0, 0], ((size >> l).max(1).div_ceil(4) as usize).pow(2)).flatten()
        }).collect();
        std::fs::write(path, assets::dds::build(size, size, total, b"DXT1", None, &data)).unwrap();
    }

    #[test]
    fn streaming_starts_small_and_loads_single_levels() {
        let dir = std::env::temp_dir().join(format!("be-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        mip_dds(&dir.join("a.dds"), 1024, 11);
        let key = TexKey { path: dir.join("a.dds"), srgb: true };
        let (d, info) = load_one(&key, true, 4096, Stream::First).unwrap();
        assert_eq!((d.width, info.native), (128, Some((1024, 1024, 11))));
        assert!(info.thumbnail.is_some());
        // Stufe 1 = 512 px, gleich der Stufe der ganzen Datei
        let (full, _) = load_one(&key, true, 4096, Stream::Off).unwrap();
        let (d, _) = load_one(&key, true, 1024 >> 1, Stream::Level(1)).unwrap();
        assert_eq!((d.width, &d.mips[..]), (512, &full.mips[1..]));
        // weniger Stufen in der Datei, als der Kopf angibt
        mip_dds(&dir.join("b.dds"), 1024, 6);
        let key = TexKey { path: dir.join("b.dds"), srgb: true };
        let (d, info) = load_one(&key, true, 4096, Stream::First).unwrap();
        assert_eq!((d.width, d.mips.len(), info.native), (128, 3, Some((1024, 1024, 6))));
        // klein: sofort ganz
        mip_dds(&dir.join("c.dds"), 64, 7);
        let (d, info) = load_one(&TexKey { path: dir.join("c.dds"), srgb: true }, true, 4096, Stream::First).unwrap();
        assert_eq!((d.width, info.native), (64, None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ganzer Ablauf: nah scharf, Budget eingehalten, weit weg nach der Wartezeit wieder klein, Index unverändert.
    #[test]
    #[ignore = "benötigt wgpu-Adapter"]
    fn streaming_follows_the_camera_gpu() {
        use render::{glam::{Mat4, Vec3}, wgpu};
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let mut desc = wgpu::DeviceDescriptor::default();
        render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
        let dir = std::env::temp_dir().join(format!("be-stream-gpu-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tex")).unwrap();
        mip_dds(&dir.join("tex/a_diffuse.dds"), 2048, 12);
        let i3d = dir.join("m.i3d");
        std::fs::write(&i3d, XML).unwrap();
        let map = MapDocument::open(&i3d).unwrap();
        let mut renderer = SceneRenderer::new(&device, &queue, Default::default());
        renderer.viewport_height = 1000;
        renderer.set_texture_demand(Some(Arc::new(|| {})));
        let mut batch = render::GeometryBatch::default();
        batch.push_mesh(&[[-1., 0., 0.], [1., 0., 0.], [0., 2., 0.]], None, Some(&[[0., 0.], [1., 0.], [0.5, 1.]]), None, &[0, 1, 2],
            &[render::MeshPart { first_index: 0, index_count: 3, base_vertex: 0 }]);
        renderer.set_geometry(&device, &queue, &batch);
        let mut inst = render::SceneInstance::new(render::MeshId(0), Mat4::IDENTITY);
        inst.material = 2;
        renderer.set_scene_instances(&[inst]);
        let refs = RefLibrary::new(map.path_config().clone(), 0, Arc::new(|| {}));
        let mut tm = TextureManager::new(renderer.texture_caps(), 4096, Arc::new(|| {}));
        let mut now = 0.0;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut run = |tm: &mut TextureManager, renderer: &mut SceneRenderer, z: f32, seconds: f64| {
            let end = now + seconds;
            while now < end {
                now += 0.05;
                std::thread::sleep(std::time::Duration::from_millis(5));
                if tm.pump(&device, &queue, renderer, false) {
                    tm.sync_materials(&map, &refs, renderer, &device, &queue);
                }
                tm.stream(now, &device, &queue, renderer);
                let eye = Vec3::new(0.0, 1.0, z);
                let cam = render::CameraParams { view: Mat4::look_to_rh(eye, Vec3::NEG_Z, Vec3::Y), proj: render::perspective_reverse_z(1.0, 1.0, 0.1), position: eye };
                renderer.prepare(&device, &queue, &cam, 0.0);
                queue.submit([]);
            }
            let Some(TexState::Loaded { id, info }) = tm.get(&dir.join("tex/a_diffuse.png"), true) else { panic!("nicht geladen") };
            (*id, info.width, renderer.stats().texture_bytes)
        };
        tm.set_streaming(Some(64 << 20));
        tm.request_map(&map);
        let (id, width, _) = run(&mut tm, &mut renderer, 2.0, 3.0);
        assert_eq!(width, 2048, "nah: volle Auflösung");
        let (far_id, width, _) = run(&mut tm, &mut renderer, 500.0, 4.0);
        assert_eq!((far_id, width), (id, 2048), "innerhalb der Wartezeit unverändert");
        assert_eq!(run(&mut tm, &mut renderer, 500.0, 3.0).1, 128, "weit weg: klein");
        tm.set_streaming(Some(1 << 20));
        let (_, width, bytes) = run(&mut tm, &mut renderer, 2.0, 3.0);
        assert_eq!(width, 1024, "Budget 1 MiB");
        assert!(bytes <= 1 << 20, "{bytes}");
        assert!(pollster::block_on(scope.pop()).is_none(), "wgpu-Validierung");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Baum aus dem Basegame (nur lesen), `None` ohne mapUS/Basegame.
    pub(crate) fn oak() -> Option<MapDocument> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, scene::OpenOptions { load_shapes: false, ..Default::default() }).ok()?;
        let oak = map.resolve_path("$data/maps/trees/oak/oak_stage05.i3d");
        if !oak.is_file() {
            eprintln!("SKIP: Basegame fehlt");
            return None;
        }
        MapDocument::open(&oak).ok()
    }

    /// Bug (Nutzer): LOD0-Laub (`treeBranchShader`, Variante SEASONAL) erscheint als deckende, zackige Dreiecke.
    /// Die Silhouette steckt nicht im Diffuse-Alpha (BC1 ohne Alpha), sondern in `mMaskMap` (R = Äste, G = Blätter).
    #[test]
    fn tree_branch_material_cuts_out_leaves() {
        let Some(map) = oak() else { return };
        let m = map.materials().iter().find(|m| m.name == "oakBranch_mat").unwrap();
        let sr = shader_render_of(&map, m);
        // alle Dateien „geladen“ (TextureId = fileId); Alpha-Analyse wie im Loader
        let analyzed = |src: &TexSource, srgb: bool| {
            let TexSource::File(fid) = src else { return None };
            let path = assets::resolve_texture_path(&map.file(*fid)?.path)?;
            let data = assets::load_texture(&path, &LoadOptions { max_size: 64 }).ok()?;
            Some((TextureId(*fid), srgb && data.alpha_info().is_some_and(|a| a.is_used())))
        };
        let desc = material_desc(m, Some(&sr), &analyzed);
        assert_eq!(desc.pass(), render::MaterialPass::Cutout, "Laub muss ausgeschnitten werden");
        assert_eq!(desc.alpha_source, AlphaSource::SeasonalMask);
        assert!(desc.season_atlas);
        assert_eq!(desc.backface_diffuse, [0.35, 0.0], "backfaceDiffuseScale (Default der XML)");
        assert!(!desc.flip_backface_normal, "isBackFaceNormalFlipped = 0");
        let mask_fid = desc.mask.expect("Maske").0;
        assert_eq!(map.file(mask_fid).unwrap().filename, "$data/maps/trees/oak/oakBranch_mask.png");
        assert_eq!(material_texture_sources(m, Some(&sr)).last(), Some(&(TexSource::File(mask_fid), false)), "Maske wird geladen (linear)");

        // objektiv: unter den Dreiecks-Schwerpunkten des Laubs (LOD0Attachments) ist die gewählte Maske deckend,
        // obwohl die Maske insgesamt überwiegend durchsichtig ist (Diffuse-Alpha wäre überall 1).
        let mesh = map.shapes().unwrap().meshes().find(|s| s.id == 2).unwrap();
        let path = assets::resolve_texture_path(&map.file(mask_fid).unwrap().path).unwrap();
        let tex = assets::load_texture(&path, &LoadOptions { max_size: 1024 }).unwrap();
        let px = tex.decode_level(0).unwrap();
        let (w, h) = (tex.width as usize, tex.height as usize);
        let alpha = |uv: [f32; 2]| {
            let g = render::geometry::gpu_uv(uv); // GPU: Zeile 0 oben
            let x = ((g[0].rem_euclid(1.0)) * w as f32) as usize;
            let y = ((g[1].rem_euclid(1.0)) * h as f32) as usize;
            let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
            (px[i] as f32 + px[i + 1] as f32) / 255.0 // R (Äste) + G (Blätter)
        };
        let uvs = mesh.uvs[0].as_deref().unwrap();
        let idx = mesh.indices_u32();
        let tris = idx.len() / 3;
        let covered = idx
            .chunks_exact(3)
            .filter(|t| {
                let c = [0, 1].map(|k| t.iter().map(|&i| uvs[i as usize][k]).sum::<f32>() / 3.0);
                alpha(c) >= 0.5
            })
            .count();
        let overall = (0..h * w).filter(|i| (px[i * 4] as f32 + px[i * 4 + 1] as f32) / 255.0 >= 0.5).count() as f32 / (w * h) as f32;
        let frac = covered as f32 / tris as f32;
        eprintln!("Laub: {tris} Dreiecke, {:.1} % Schwerpunkte deckend; Maske insgesamt {:.1} % deckend", frac * 100.0, overall * 100.0);
        assert!(frac > 0.7 && frac > 1.5 * overall, "{frac} vs. {overall}");
        assert!(overall < 0.5, "{overall}");
    }

    pub(crate) fn shader_render_of(map: &MapDocument, m: &Material) -> ShaderRender {
        let cache = ShaderCache::default();
        let file = |fid: u32| map.file(fid).map(|f| (f.filename.clone(), f.path.clone()));
        let ms = cache.material_shader(m, &file).expect("Custom-Shader");
        assert!(ms.xml.is_some(), "{}", ms.path.display());
        shader_render(&ms, &|s| map.resolve_path(s))
    }


    /// Bug (Nutzer): LOD1 (`billboardSemiOctahedronShader`) als dunkle braune Klötze: feste, geratene Kachel,
    /// kein Ausschnitt. Erwartet: Impostor-Familie mit aabb-Parametern, Alpha aus `mMaskMap`.
    #[test]
    fn billboard_material_is_impostor_with_mask() {
        let Some(map) = oak() else { return };
        let m = map.materials().iter().find(|m| m.name == "oak_stage05LOD_mat").unwrap();
        let sr = shader_render_of(&map, m);
        let all = |src: &TexSource, _: bool| match src {
            TexSource::File(fid) => Some((TextureId(*fid), false)),
            TexSource::Path(_) => None,
        };
        let desc = material_desc(m, Some(&sr), &all);
        assert!(desc.is_billboard(), "{:?}", desc.family);
        let bb = desc.billboard.unwrap();
        assert_eq!((bb.center, bb.half_extent, bb.grid), ([0.131, 12.039, 0.438], [11.342, 13.259, 13.203], 8.0));
        assert_eq!(desc.pass(), render::MaterialPass::Impostor, "eigene Impostor-Pipelines (Alpha-Test im fs_billboard)");
        assert!(desc.alpha_test && desc.mask.is_some(), "Ausschnitt aus der Maske");
        assert_eq!((desc.alpha_source, desc.season_atlas, desc.alpha_threshold), (AlphaSource::SeasonalMask, true, 0.5));
        assert_eq!(desc.backface_diffuse, [0.35, 1.0]);
        assert_eq!(map.file(desc.mask.unwrap().0).unwrap().filename, "$data/maps/trees/oak/oak_stage05LOD_mask.png");
    }

    /// Impostor-Kachelwahl gegen echte Daten: Für jede Kachel (GIANTS-Raster, Zeile 0 = unten im Bild) liegt die
    /// orthografische Projektion der LOD0-Geometrie entlang der Kachel-Blickrichtung auf deckenden Texeln der
    /// Maske (R + G). Die Alternative ohne Zeilen-Spiegelung passt deutlich schlechter.
    #[test]
    fn impostor_tiles_match_lod0_silhouette() {
        use render::assets::shader_xml::{hemi_octahedron_dir, impostor_image_row};
        let Some(map) = oak() else { return };
        let m = map.materials().iter().find(|m| m.name == "oak_stage05LOD_mat").unwrap();
        let sr = shader_render_of(&map, m);
        let bb = sr.billboard.unwrap();
        let Some(TexSource::File(mask)) = sr.mask else { panic!("Maske") };
        let path = assets::resolve_texture_path(&map.file(mask).unwrap().path).unwrap();
        let tex = assets::load_texture(&path, &LoadOptions { max_size: 1024 }).unwrap();
        let px = tex.decode_level(0).unwrap();
        let size = tex.width as usize;
        let grid = bb.grid as u32;
        let tile = size / grid as usize;
        let points: Vec<[f32; 3]> = map.shapes().unwrap().meshes().filter(|s| s.id == 1 || s.id == 2).flat_map(|s| s.positions.iter().copied()).collect();
        let score = |flip: bool| {
            let mut sum = 0.0;
            let mut worst = f32::MAX;
            for fx in 0..grid {
                for fy in 0..grid {
                    let n = hemi_octahedron_dir([fx as f32 / (grid - 1) as f32, fy as f32 / (grid - 1) as f32]);
                    let n = render::glam::Vec3::from(n);
                    let up = if n.y.abs() <= 0.999 { render::glam::Vec3::Y } else { render::glam::Vec3::Z };
                    let px_ = n.cross(up).normalize();
                    let py_ = px_.cross(n).normalize();
                    let row = if flip { impostor_image_row(fy, grid) } else { fy } as usize;
                    let (mut hit, mut cnt) = (0.0, 0);
                    for p in &points {
                        let q = render::glam::Vec3::from(*p) - render::glam::Vec3::from(bb.center);
                        let u = q.dot(-px_) / (2.0 * bb.half_extent[0]) + 0.5;
                        let v = 0.5 - q.dot(py_) / (2.0 * bb.half_extent[1]);
                        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                            continue;
                        }
                        let x = fx as usize * tile + (u * tile as f32) as usize;
                        let y = row * tile + (v * tile as f32) as usize;
                        let i = (y * size + x) * 4;
                        hit += ((px[i] as f32 + px[i + 1] as f32) / 255.0).min(1.0);
                        cnt += 1;
                    }
                    let s = hit / cnt.max(1) as f32;
                    sum += s;
                    worst = worst.min(s);
                }
            }
            (sum / (grid * grid) as f32, worst)
        };
        let (good, worst) = score(true);
        let (bad, _) = score(false);
        eprintln!("Impostor-Kacheln: Ø Deckung {good:.3} (schlechteste Kachel {worst:.3}), ungespiegelt {bad:.3}");
        assert!(good > 0.75 && worst > 0.7, "{good} {worst}");
        assert!(good > bad + 0.05, "{good} vs. {bad}");
    }

}
