//! Bearbeitbare Terrain-Raster: Heightmap (`heightMapId`, 16-bit-PNG) und Textur-Weights (je `<Layer>` eine
//! 8-bit-Weight-Map, im Editor als Top-4 pro Texel gepackt, siehe `terrain::weights`).
//!
//! Die App hängt beide nach dem Laden an das Dokument ([`MapDocument::attach_heightmap`],
//! [`MapDocument::attach_terrain_weights`]); Änderungen laufen wie Data Planes über den Undo-Verlauf.
//! Pinselstriche ([`MapDocument::begin_stroke`]) sichern jede berührte Kachel ([`TILE`]²) einmal im Vorher-Zustand
//! und legen beim Abschluss je geänderter Kachel ein Delta an: ein Strich = ein Undo-Schritt, Speicher ∝ Fläche.
//! Das gilt auch für Data Planes, die während eines Strichs bearbeitet werden.

use std::collections::HashMap;
use std::sync::{Arc, RwLock, RwLockReadGuard};
use std::path::{Path, PathBuf};

use terrain::grid::Grid;
use terrain::weights::{PackedWeights, SLOTS};

use crate::document::MapDocument;
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Kantenlänge einer Undo-Kachel (Texel).
pub const TILE: usize = 64;

/// Gepackter Weight-Texel: (Layer-Indizes, Gewichte), absteigend nach Gewicht.
pub type WeightTexel = ([u8; SLOTS], [u8; SLOTS]);

pub(crate) struct HeightStore {
    pub grid: Arc<RwLock<Grid<u16>>>,
    pub dirty: bool,
}

pub(crate) struct WeightStore {
    pub packed: Arc<PackedWeights>,
    /// Je Layer: geändertes Rechteck seit Laden/Speichern (Vereinigung), `None` = unverändert.
    pub dirty: Vec<Option<[usize; 4]>>,
    /// Bit je Texel: seit Laden/Speichern verändert. Nur diese Texel werden beim Speichern aus den (verlustbehafteten,
    /// Top-4) gepackten Weights geschrieben, alle anderen bleiben exakt wie im Original.
    pub touched: Vec<u64>,
}

#[derive(Default)]
pub(crate) struct Rasters {
    pub heights: Option<HeightStore>,
    pub weights: Option<WeightStore>,
    /// Weight-Map-Dateien beim Laden bzw. letzten Speichern. Fehlt eine davon später in den `<Layer>`, wurde ihr
    /// Layer gelöscht: Speichern an derselben Stelle entfernt die Datei.
    pub saved_weight_files: Option<Vec<PathBuf>>,
}

/// Vollständiger Weight-Zustand für Layer-Strukturänderungen (Bodentextur anlegen/löschen): Indizes verschieben sich,
/// deshalb wird alles auf einmal getauscht. `packed` wird mit dem Dokument geteilt, solange nichts gemalt wird.
#[derive(Clone)]
pub(crate) struct WeightLayout {
    pub packed: Arc<PackedWeights>,
    pub dirty: Vec<Option<[usize; 4]>>,
    pub touched: Vec<u64>,
}

impl std::fmt::Debug for WeightLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WeightLayout({}×{}, {} Layer)", self.packed.width, self.packed.height, self.dirty.len())
    }
}

/// Änderung an einem Raster-Rechteck (Teil eines Undo-Eintrags).
#[derive(Clone, Debug)]
pub(crate) enum RasterDelta {
    Heights { rect: [usize; 4], before: Vec<u16>, after: Vec<u16> },
    Weights { rect: [usize; 4], before: Vec<WeightTexel>, after: Vec<WeightTexel> },
    /// Layer eingefügt/gelöscht (`None` = noch keine Weights).
    WeightLayout { before: Option<Arc<WeightLayout>>, after: Option<Arc<WeightLayout>> },
    /// Pixel einer Data Plane.
    PlanePixels(crate::planes::PlaneDelta),
    /// Data Plane strukturell umgebaut oder angelegt/entfernt (`None` = nicht geladen bzw. nicht vorhanden).
    Plane { file_id: u32, before: Option<Arc<crate::foliage_edit::PlaneSnapshot>>, after: Option<Arc<crate::foliage_edit::PlaneSnapshot>> },
}

/// Offener Pinselstrich: Vorher-Zustand je berührter Kachel.
#[derive(Default)]
pub(crate) struct Stroke {
    heights: HashMap<(usize, usize), Vec<u16>>,
    weights: HashMap<(usize, usize), Vec<WeightTexel>>,
    planes: HashMap<(u32, usize, usize), Vec<u32>>,
}

/// Rechteck `[x, y, w, h]` auf `width × height` geklemmt (`None` = leer).
pub(crate) fn clip(rect: [usize; 4], width: usize, height: usize) -> Option<[usize; 4]> {
    let [x, y, w, h] = rect;
    let (x1, y1) = ((x + w).min(width), (y + h).min(height));
    (x < x1 && y < y1).then(|| [x, y, x1 - x, y1 - y])
}

/// Kacheln (Index, Rechteck), die `rect` überdeckt.
pub(crate) fn tiles(rect: [usize; 4], width: usize, height: usize) -> impl Iterator<Item = ((usize, usize), [usize; 4])> {
    let [x, y, w, h] = rect;
    let (tx0, ty0, tx1, ty1) = (x / TILE, y / TILE, (x + w).div_ceil(TILE), (y + h).div_ceil(TILE));
    (ty0..ty1).flat_map(move |ty| {
        (tx0..tx1).map(move |tx| {
            let r = [tx * TILE, ty * TILE, TILE.min(width - tx * TILE), TILE.min(height - ty * TILE)];
            ((tx, ty), r)
        })
    })
}

/// Kleinstes Rechteck um beide.
pub fn union(a: Option<[usize; 4]>, b: [usize; 4]) -> [usize; 4] {
    let Some(a) = a else { return b };
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
    [x0, y0, x1 - x0, y1 - y0]
}

/// Nur das kleinste geänderte Rechteck der Kachel im Verlauf behalten.
fn crop_delta<T: Copy + Eq>([x, y, w, h]: [usize; 4], before: Vec<T>, after: Vec<T>) -> Option<([usize; 4], Vec<T>, Vec<T>)> {
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for (j, (a, b)) in before.chunks_exact(w).zip(after.chunks_exact(w)).enumerate() {
        if a == b { continue; }
        top = top.min(j);
        bottom = j + 1;
        left = left.min(a.iter().zip(b).position(|(a, b)| a != b).unwrap());
        right = right.max(a.iter().zip(b).rposition(|(a, b)| a != b).unwrap() + 1);
    }
    if top == h { return None; }
    let rect = [x + left, y + top, right - left, bottom - top];
    let crop = |data: Vec<T>| {
        if rect[2] == w && rect[3] == h { return data; }
        let mut out = Vec::with_capacity(rect[2] * rect[3]);
        for row in top..bottom {
            out.extend_from_slice(&data[row * w + left..row * w + right]);
        }
        out
    };
    Some((rect, crop(before), crop(after)))
}

fn read_grid<T: terrain::grid::Pixel>(g: &Grid<T>, [x0, y0, w, h]: [usize; 4]) -> Vec<T> {
    let mut v = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        v.extend_from_slice(&g.data[y * g.width + x0..][..w]);
    }
    v
}

fn write_grid<T: terrain::grid::Pixel>(g: &mut Grid<T>, [x0, y0, w, h]: [usize; 4], values: &[T]) {
    for y in 0..h {
        let row = (y0 + y) * g.width + x0;
        g.data[row..row + w].copy_from_slice(&values[y * w..][..w]);
    }
}

fn read_weights(p: &PackedWeights, [x0, y0, w, h]: [usize; 4]) -> Vec<WeightTexel> {
    let mut v = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        let i = y * p.width + x0;
        v.extend(p.indices[i..i + w].iter().copied().zip(p.weights[i..i + w].iter().copied()));
    }
    v
}

fn write_weights(p: &mut PackedWeights, [x0, y0, w, h]: [usize; 4], values: &[WeightTexel]) {
    for y in 0..h {
        for x in 0..w {
            let i = (y0 + y) * p.width + x0 + x;
            (p.indices[i], p.weights[i]) = values[y * w + x];
        }
    }
}

/// Weight eines Layers an einem gepackten Texel.
pub fn texel_weight(t: &WeightTexel, layer: usize) -> u8 {
    (0..SLOTS).find(|&s| t.1[s] > 0 && t.0[s] as usize == layer).map_or(0, |s| t.1[s])
}

impl WeightStore {
    /// Texel, deren Wert zwischen `before` und `after` wechselt, als verändert markieren.
    fn touch(&mut self, [x0, y0, w, _]: [usize; 4], before: &[WeightTexel], after: &[WeightTexel]) {
        for (k, (a, b)) in before.iter().zip(after).enumerate() {
            if a != b {
                let i = (y0 + k / w) * self.packed.width + x0 + k % w;
                self.touched[i / 64] |= 1 << (i % 64);
            }
        }
    }

    fn is_touched(&self, i: usize) -> bool {
        self.touched[i / 64] & (1 << (i % 64)) != 0
    }

    /// Alle Layer, die in `texels` Gewicht haben, bekommen `rect` als geändert.
    fn mark(&mut self, rect: [usize; 4], texels: &[WeightTexel]) {
        let mut seen = [false; 256];
        for (idx, w) in texels {
            for s in 0..SLOTS {
                if w[s] > 0 {
                    seen[idx[s] as usize] = true;
                }
            }
        }
        for (l, _) in seen.iter().enumerate().filter(|(_, s)| **s) {
            if l < self.dirty.len() {
                self.dirty[l] = Some(union(self.dirty[l], rect));
            }
        }
    }
}

/// Was beim Speichern geschrieben wird (Ziele vorab auf Schreibschutz geprüft).
#[derive(Default)]
pub(crate) struct RasterSavePlan {
    heights: Option<PathBuf>,
    /// (Layer, Ziel, bisherige Datei)
    weights: Vec<(usize, PathBuf, Option<PathBuf>)>,
}

impl MapDocument {
    // ------------------------------------------------------------------ Heightmap

    /// Heightmap anhängen (die App lädt sie ohnehin für das Rendering). Verwirft frühere Änderungen.
    pub fn attach_heightmap(&mut self, grid: Grid<u16>) {
        self.attach_shared_heightmap(Arc::new(RwLock::new(grid)));
    }

    pub fn attach_shared_heightmap(&mut self, grid: Arc<RwLock<Grid<u16>>>) {
        self.rasters.heights = Some(HeightStore { grid, dirty: false });
    }

    /// Heightmap aus `heightMapId` laden, falls noch nicht angehängt.
    pub fn load_heightmap(&mut self) -> Result<()> {
        if self.rasters.heights.is_some() {
            return Ok(());
        }
        let file = self.heightmap_file().ok_or_else(|| SceneError::Invalid(t!("Terrain without heightMapId/<File>").into()))?;
        let path = self.file(file).map(|f| f.path.clone()).expect("geprüft");
        let grid = terrain::png_io::load_heightmap(&path).map_err(|e| SceneError::Invalid(format!("{}: {e}", path.display())))?;
        self.attach_heightmap(grid);
        Ok(())
    }

    pub fn shared_heightmap(&self) -> Option<Arc<RwLock<Grid<u16>>>> {
        self.rasters.heights.as_ref().map(|h| h.grid.clone())
    }

    pub fn heightmap(&self) -> Option<RwLockReadGuard<'_, Grid<u16>>> {
        self.rasters.heights.as_ref().map(|h| h.grid.read().unwrap())
    }

    fn heightmap_file(&self) -> Option<u32> {
        let t = self.terrain_node()?;
        let id = self.attr(t, "heightMapId")?.trim().parse().ok()?;
        self.file(id).map(|_| id)
    }

    /// Ändert ein Rechteck der Heightmap (Teil des offenen Strichs bzw. der Transaktion, sonst eigener
    /// Undo-Schritt `label`). Rückgabe: geänderte Texel.
    pub fn edit_heights(&mut self, label: &str, rect: [usize; 4], f: impl FnOnce(&mut Grid<u16>, [usize; 4])) -> Result<usize> {
        let store = self.rasters.heights.as_mut().ok_or_else(|| SceneError::Invalid(t!("no heightmap loaded").into()))?;
        let mut grid = store.grid.write().unwrap();
        let (w, h) = (grid.width, grid.height);
        let Some(rect) = clip(rect, w, h) else { return Ok(0) };
        if let Some(s) = &mut self.stroke {
            for (t, r) in tiles(rect, w, h) {
                s.heights.entry(t).or_insert_with(|| read_grid(&grid, r));
            }
        }
        let before = read_grid(&grid, rect);
        f(&mut grid, rect);
        let after = read_grid(&grid, rect);
        drop(grid);
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        if changed == 0 {
            return Ok(0);
        }
        store.dirty = true;
        self.changes.heights_changed.push(rect);
        if self.stroke.is_some() {
            self.revision += 1;
        } else {
            self.record_raster_edit(label, RasterDelta::Heights { rect, before, after });
        }
        Ok(changed)
    }

    // ------------------------------------------------------------------ Weights

    /// Gepackte Weight-Maps anhängen (Layer-Index = Position der `<Layer>`). Verwirft frühere Änderungen.
    pub fn attach_terrain_weights(&mut self, packed: PackedWeights) {
        let n = self.weight_files().len();
        let touched = vec![0u64; (packed.width * packed.height).div_ceil(64)];
        self.rasters.weights = Some(WeightStore { packed: Arc::new(packed), dirty: vec![None; n], touched });
        if self.rasters.saved_weight_files.is_none() {
            self.rasters.saved_weight_files = Some(self.weight_paths());
        }
    }

    /// Aufgelöste Pfade der Weight-Maps aller `<Layer>`.
    pub(crate) fn weight_paths(&self) -> Vec<PathBuf> {
        self.weight_files().into_iter().flatten().filter_map(|id| self.file(id).map(|f| f.path.clone())).collect()
    }

    pub(crate) fn weight_layout(&self) -> Option<Arc<WeightLayout>> {
        self.rasters.weights.as_ref().map(|w| Arc::new(WeightLayout { packed: w.packed.clone(), dirty: w.dirty.clone(), touched: w.touched.clone() }))
    }

    /// Setzt den ganzen Weight-Zustand (Undo/Redo von Layer-Strukturänderungen).
    pub(crate) fn set_weight_layout(&mut self, layout: Option<&WeightLayout>) {
        self.rasters.weights = layout.map(|l| WeightStore { packed: l.packed.clone(), dirty: l.dirty.clone(), touched: l.touched.clone() });
        if let Some(w) = &self.rasters.weights {
            self.changes.weights_changed.push([0, 0, w.packed.width, w.packed.height]);
        }
        self.changes.terrain_layers_changed = true;
        self.revision += 1;
    }

    /// Dateien aus `saved`, die nicht mehr in `current` stehen, löschen (nie geschützte Pfade).
    pub(crate) fn delete_removed<'a>(&self, saved: impl Iterator<Item = &'a PathBuf>, current: &[PathBuf]) -> Vec<PathBuf> {
        let removed = saved.filter(|p| !current.contains(*p) && !self.path_config().is_protected(p) && p.is_file());
        // Schlägt das Löschen fehl, bleibt nur eine unbenutzte Datei liegen.
        removed.filter(|p| std::fs::remove_file(p).is_ok()).cloned().collect()
    }

    /// Ordner neuer Dateien: wie die erste, auf die `attr` der `tag`-Kinder von `parent` zeigt, sonst `data/`.
    pub(crate) fn dir_of_first(&self, parent: Option<NodeId>, tag: &str, attr: &str) -> String {
        let doc = self.document();
        let id = |c: NodeId| doc.get(c, attr)?.trim().parse::<u32>().ok();
        let files = parent.into_iter().flat_map(|p| doc.children(p)).filter(|&c| doc.tag(c) == tag).filter_map(id).filter_map(|id| self.file(id));
        let first = files.map(|f| f.filename.as_str()).next();
        first.and_then(|f| Some(f[..=f.rfind('/')?].to_string())).unwrap_or_else(|| "data/".into())
    }

    /// Weight-Dateien gelöschter Layer entfernen (nur beim Speichern an dieselbe Stelle, nie geschützte Pfade).
    pub(crate) fn delete_removed_weight_files(&mut self) -> Vec<PathBuf> {
        self.delete_removed(self.rasters.saved_weight_files.iter().flatten(), &self.weight_paths())
    }

    pub fn terrain_weights(&self) -> Option<&PackedWeights> {
        self.rasters.weights.as_ref().map(|w| w.packed.as_ref())
    }

    /// Nur während eines vollständigen Farbaufbaus hält der Worker einen Snapshot.
    pub fn weight_snapshot(&self) -> Option<Arc<PackedWeights>> {
        self.rasters.weights.as_ref().map(|w| w.packed.clone())
    }

    /// `weightMapId` je `<Layer>` (Dokumentreihenfolge = Layer-Index).
    fn weight_files(&self) -> Vec<Option<u32>> {
        let Some(t) = self.terrain_node() else { return Vec::new() };
        let doc = self.document();
        let Some(layers) = doc.find(t, "Layers") else { return Vec::new() };
        doc.children(layers)
            .filter(|&c| doc.tag(c) == "Layer")
            .map(|c| doc.get(c, "weightMapId").and_then(|v| v.trim().parse::<u32>().ok()).filter(|&id| self.file(id).is_some()))
            .collect()
    }

    /// Ändert ein Rechteck der gepackten Weights (wie [`Self::edit_heights`]).
    pub fn edit_weights(&mut self, label: &str, rect: [usize; 4], f: impl FnOnce(&mut PackedWeights, [usize; 4])) -> Result<usize> {
        let store = self.rasters.weights.as_mut().ok_or_else(|| SceneError::Invalid(t!("texture weights not loaded yet").into()))?;
        let (w, h) = (store.packed.width, store.packed.height);
        let Some(rect) = clip(rect, w, h) else { return Ok(0) };
        if let Some(s) = &mut self.stroke {
            for (t, r) in tiles(rect, w, h) {
                s.weights.entry(t).or_insert_with(|| read_weights(&store.packed, r));
            }
        }
        let before = read_weights(&store.packed, rect);
        f(Arc::make_mut(&mut store.packed), rect);
        let after = read_weights(&store.packed, rect);
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        if changed == 0 {
            return Ok(0);
        }
        store.mark(rect, &before);
        store.mark(rect, &after);
        store.touch(rect, &before, &after);
        self.changes.weights_changed.push(rect);
        if self.stroke.is_some() {
            self.revision += 1;
        } else {
            self.record_raster_edit(label, RasterDelta::Weights { rect, before, after });
        }
        Ok(changed)
    }

    // ------------------------------------------------------------------ Striche

    /// Beginnt einen Pinselstrich (= ein Undo-Schritt `label`) bis [`Self::end_stroke`]. Heightmap, Weights und
    /// Data Planes sichern dabei nur den Vorher-Zustand berührter Kacheln.
    pub fn begin_stroke(&mut self, label: &str) {
        if self.stroke.is_none() {
            self.begin_transaction(label);
            self.stroke = Some(Stroke::default());
        }
    }

    /// Schließt den Strich ab (ein Undo-Schritt, leer = keiner).
    pub fn end_stroke(&mut self) {
        self.commit_transaction();
    }

    /// Alle Raster-Änderungen von `f` als ein Strich (Kachel-Undo) innerhalb der offenen Transaktion, sonst als eigener
    /// Undo-Schritt `label`.
    pub fn with_stroke<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.stroke.is_some() {
            return f(self);
        }
        self.with_transaction(label, |m| {
            m.stroke = Some(Stroke::default());
            let r = f(m);
            let (raster, planes) = m.take_stroke_deltas();
            raster.into_iter().for_each(|d| m.record_raster_edit(label, d));
            planes.into_iter().for_each(|d| m.record_plane_edit(label, d));
            r
        })
    }

    pub fn in_stroke(&self) -> bool {
        self.stroke.is_some()
    }

    /// Vorher-Zustand der Plane-Kacheln im Rechteck sichern (nur im Strich).
    pub(crate) fn stroke_plane_tiles(&mut self, file_id: u32, rect: [usize; 4]) {
        let (Some(s), Some(img)) = (self.stroke.as_mut(), self.planes.loaded.get(&file_id).map(|p| &p.image)) else { return };
        let (w, h) = (img.width(), img.height());
        for ((tx, ty), r) in tiles(rect, w, h) {
            s.planes.entry((file_id, tx, ty)).or_insert_with(|| crate::planes::read_rect(img, r));
        }
    }

    /// Strich in Deltas umwandeln (Kacheln mit Änderung). Liefert (Raster, Planes).
    pub(crate) fn take_stroke_deltas(&mut self) -> (Vec<RasterDelta>, Vec<crate::planes::PlaneDelta>) {
        let Some(s) = self.stroke.take() else { return Default::default() };
        let mut raster = Vec::new();
        if let Some(store) = &self.rasters.heights {
            let grid = store.grid.read().unwrap();
            let (w, h) = (grid.width, grid.height);
            for ((tx, ty), before) in s.heights {
                let rect = clip([tx * TILE, ty * TILE, TILE, TILE], w, h).expect("Kachel im Bild");
                let after = read_grid(&grid, rect);
                if let Some((rect, before, after)) = crop_delta(rect, before, after) {
                    raster.push(RasterDelta::Heights { rect, before, after });
                }
            }
        }
        if let Some(store) = &self.rasters.weights {
            let (w, h) = (store.packed.width, store.packed.height);
            for ((tx, ty), before) in s.weights {
                let rect = clip([tx * TILE, ty * TILE, TILE, TILE], w, h).expect("Kachel im Bild");
                let after = read_weights(&store.packed, rect);
                if let Some((rect, before, after)) = crop_delta(rect, before, after) {
                    raster.push(RasterDelta::Weights { rect, before, after });
                }
            }
        }
        let mut planes = Vec::new();
        for ((file_id, tx, ty), before) in s.planes {
            let Some(img) = self.planes.loaded.get(&file_id).map(|p| &p.image) else { continue };
            let rect = clip([tx * TILE, ty * TILE, TILE, TILE], img.width(), img.height()).expect("Kachel im Bild");
            let after = crate::planes::read_rect(img, rect);
            if let Some((rect, before, after)) = crop_delta(rect, before, after) {
                planes.push(crate::planes::PlaneDelta { file_id, rect, before, after });
            }
        }
        (raster, planes)
    }

    /// Strich verwerfen: Vorher-Zustand aller berührten Kacheln zurückschreiben.
    pub(crate) fn cancel_stroke(&mut self) {
        let (raster, planes) = self.take_stroke_deltas();
        self.apply_rasters(&raster, true);
        for d in planes.iter().rev() {
            d.undo(&mut self.planes);
            self.changes.planes_changed.push((d.file_id, d.rect));
        }
    }

    pub(crate) fn apply_rasters(&mut self, deltas: &[RasterDelta], undo: bool) {
        if deltas.is_empty() {
            return;
        }
        self.revision += 1;
        let ordered: Box<dyn Iterator<Item = &RasterDelta>> = if undo { Box::new(deltas.iter().rev()) } else { Box::new(deltas.iter()) };
        for d in ordered {
            match d {
                RasterDelta::Heights { rect, before, after } => {
                    let Some(s) = &mut self.rasters.heights else { continue };
                    write_grid(&mut s.grid.write().unwrap(), *rect, if undo { before } else { after });
                    s.dirty = true;
                    self.changes.heights_changed.push(*rect);
                }
                RasterDelta::PlanePixels(d) => {
                    if undo {
                        d.undo(&mut self.planes);
                    } else {
                        d.redo(&mut self.planes);
                    }
                    self.changes.planes_changed.push((d.file_id, d.rect));
                }
                RasterDelta::WeightLayout { before, after } => {
                    self.set_weight_layout(if undo { before.as_deref() } else { after.as_deref() });
                }
                RasterDelta::Plane { file_id, before, after } => {
                    self.set_plane_snapshot(*file_id, if undo { before.as_deref() } else { after.as_deref() });
                }
                RasterDelta::Weights { rect, before, after } => {
                    let Some(s) = &mut self.rasters.weights else { continue };
                    write_weights(Arc::make_mut(&mut s.packed), *rect, if undo { before } else { after });
                    s.mark(*rect, before);
                    s.mark(*rect, after);
                    s.touch(*rect, before, after);
                    self.changes.weights_changed.push(*rect);
                }
            }
        }
    }

    // ------------------------------------------------------------------ Speichern

    /// Heightmap oder Weights seit Laden/Speichern geändert.
    pub fn dirty_rasters(&self) -> bool {
        self.rasters.heights.as_ref().is_some_and(|h| h.dirty) || self.rasters.weights.as_ref().is_some_and(|w| w.dirty.iter().any(Option::is_some))
    }

    /// Ziele der geänderten Raster relativ zu `base`; prüft den Schreibschutz, bevor etwas geschrieben wird.
    pub(crate) fn raster_save_plan(&self, base: &Path) -> Result<RasterSavePlan> {
        let mut plan = RasterSavePlan::default();
        let target = |id: u32| -> Result<PathBuf> {
            let f = self.file(id).expect("geprüft");
            let t = self.path_config().resolve(base, &f.filename);
            if self.path_config().is_protected(&t) {
                return Err(SceneError::ProtectedPath(t));
            }
            Ok(t)
        };
        if self.rasters.heights.as_ref().is_some_and(|h| h.dirty) {
            let id = self.heightmap_file().ok_or_else(|| SceneError::Invalid(t!("Terrain without heightMapId/<File>").into()))?;
            plan.heights = Some(target(id)?);
        }
        if let Some(w) = &self.rasters.weights {
            let files = self.weight_files();
            for (layer, d) in w.dirty.iter().enumerate() {
                if d.is_none() {
                    continue;
                }
                let Some(Some(id)) = files.get(layer) else { continue };
                plan.weights.push((layer, target(*id)?, self.file(*id).map(|f| f.path.clone())));
            }
        }
        Ok(plan)
    }

    /// Schreibt die Raster nach Plan. Weight-Maps: Original lesen und nur das geänderte Rechteck aus den gepackten
    /// Weights ersetzen (Texel mit mehr als vier Layern bleiben außerhalb davon exakt).
    pub(crate) fn save_rasters(&mut self, plan: RasterSavePlan) -> Result<Vec<PathBuf>> {
        for t in plan.heights.iter().chain(plan.weights.iter().map(|w| &w.1)) {
            if let Some(dir) = t.parent() {
                std::fs::create_dir_all(dir).map_err(|e| SceneError::Io { path: dir.to_path_buf(), source: e })?;
            }
        }
        let mut written = Vec::new();
        self.encode_rasters(plan, |path, bytes| {
            crate::document::write_atomic(&path, &bytes)?;
            written.push(path);
            Ok(())
        })?;
        Ok(written)
    }

    pub(crate) fn encode_rasters(&self, plan: RasterSavePlan, mut emit: impl FnMut(PathBuf, Vec<u8>) -> Result<()>) -> Result<()> {
        let io = |p: &Path, e: terrain::Error| SceneError::Invalid(format!("{}: {e}", p.display()));
        if let (Some(t), Some(store)) = (plan.heights, self.rasters.heights.as_ref()) {
            let mut bytes = Vec::new();
            terrain::png_io::write_heightmap(&mut bytes, &store.grid.read().unwrap()).map_err(|e| io(&t, e))?;
            emit(t, bytes)?;
        }
        if let Some(store) = self.rasters.weights.as_ref() {
            let p = &store.packed;
            for (layer, target, source) in plan.weights {
                let rect = store.dirty[layer].expect("im Plan");
                let mut g = source
                    .as_deref()
                    .and_then(|s| terrain::png_io::load_weight(s).ok())
                    .filter(|g| (g.width, g.height) == (p.width, p.height))
                    .unwrap_or_else(|| {
                        // Ohne Original: ganze Karte aus den gepackten Weights
                        let mut g = Grid::<u8>::new(p.width, p.height);
                        for (i, v) in g.data.iter_mut().enumerate() {
                            *v = texel_weight(&(p.indices[i], p.weights[i]), layer);
                        }
                        g
                    });
                let [x0, y0, w, h] = rect;
                for y in y0..y0 + h {
                    for x in x0..x0 + w {
                        let i = y * p.width + x;
                        if store.is_touched(i) {
                            g.data[i] = texel_weight(&(p.indices[i], p.weights[i]), layer);
                        }
                    }
                }
                let mut bytes = Vec::new();
                terrain::png_io::write_weight(&mut bytes, &g).map_err(|e| io(&target, e))?;
                emit(target, bytes)?;
            }
        }
        Ok(())
    }

    /// Nach vollständig erfolgreichem Speichern (auch der i3d): Raster gelten als sauber. Schlägt vorher etwas fehl,
    /// bleiben sie geändert und werden beim nächsten Speichern erneut geschrieben.
    pub(crate) fn mark_rasters_saved(&mut self) {
        if let Some(h) = &mut self.rasters.heights {
            h.dirty = false;
        }
        if let Some(w) = &mut self.rasters.weights {
            w.dirty.iter_mut().for_each(|d| *d = None);
            w.touched.iter_mut().for_each(|t| *t = 0);
        }
    }

    /// Weltlage des Terrain-Ursprungs (für Pinsel und Abfragen).
    pub(crate) fn terrain_origin(&self) -> Option<glam::Vec3> {
        let t: NodeId = self.terrain_node()?;
        Some(self.world_matrix(t).map_or(glam::Vec3::ZERO, |m| m.w_axis.truncate()))
    }
}
