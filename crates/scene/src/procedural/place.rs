//! Platzieren und Entfernen in einer Fläche, für freies Malen und Regeln.

use std::collections::HashMap;
use std::path::Path;

use glam::{Mat4, Vec2, Vec3};
use rayon::prelude::*;

use super::rules::foliage_value;
use super::{default_spacing, Item, Kind, Preset, Rule, RuleNoise, RuleScript, Source, LOCK_FOLIAGE, LOCK_TEXTURE, LOCK_TREES, TARGET_GROUP};
use crate::brush::{Brush, hash01, variant, BitsMatch, NoiseParams, PaintFilter, PlaneCondition, RasterMap};
use crate::math::{fmt_g, fmt_vec3};
use crate::planes::PlaneImage;
use crate::{Command, MapDocument, NewNode, NewParent, NodeId, NodeKind, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Mögliche Plätze je Rasterzelle beim Verteilen der Bäume.
const TREE_TRIES: usize = 8;
/// Bäume je Quadrat aus dem Abstand; dichter lassen sie sich zufällig kaum packen.
const PACKING: f32 = 0.7;

/// Fläche mit Stärke 0–1 an jedem Punkt (x/z) innerhalb von `min`..`max`.
pub struct Area<'a> {
    pub min: Vec2,
    pub max: Vec2,
    pub weight: &'a (dyn Fn(Vec2) -> f32 + Sync),
}

/// Fläche eines Pinselzugs von `from` nach `to`.
#[derive(Clone, Copy, Debug)]
pub struct Capsule {
    pub brush: Brush,
    pub from: Vec2,
    pub to: Vec2,
}

impl Capsule {
    pub fn weight(&self, p: Vec2) -> f32 {
        let d = self.to - self.from;
        let t = if d.length_squared() > 1e-9 { ((p - self.from).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        Brush { center: self.from + d * t, ..self.brush }.falloff(p)
    }

    /// Umgebendes Rechteck (von, bis).
    pub fn bounds(&self) -> (Vec2, Vec2) {
        let r = Vec2::splat(self.brush.radius);
        (self.from.min(self.to) - r, self.from.max(self.to) + r)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaceOptions {
    /// TransformGroup für Bäume, wird bei Bedarf angelegt.
    pub target: String,
    /// Texturen, Foliage bzw. Bäume nicht anfassen (`LOCK_…`).
    pub locks: u32,
    /// Sperren der Blockmaske beachten.
    pub use_block_mask: bool,
    /// Felder (Feldboden der Map) aussparen.
    pub skip_fields: bool,
    /// Vorhandene Foliage in den benutzten Density Maps ersetzen (sonst nur überschreiben, wo etwas platziert wird).
    pub replace_foliage: bool,
}

impl Default for PlaceOptions {
    fn default() -> Self {
        Self { target: TARGET_GROUP.into(), locks: 0, use_block_mask: true, skip_fields: true, replace_foliage: true }
    }
}

impl PlaceOptions {
    fn locked(&self, kind: Kind) -> bool {
        self.locks & lock_bit(kind) != 0
    }
}

fn lock_bit(kind: Kind) -> u32 {
    match kind {
        Kind::Tree => LOCK_TREES,
        Kind::Foliage => LOCK_FOLIAGE,
        Kind::Texture => LOCK_TEXTURE,
    }
}

/// Führt das Python-Skript einer Regel aus ([`Rule::python`]), Fehlertext bei Abbruch.
pub type ScriptRunner<'a> = &'a mut dyn FnMut(&mut MapDocument, &Rule, &PlaceOptions) -> std::result::Result<(), String>;

/// Was sich geändert hat: Bäume, Foliage- und Textur-Texel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceStats {
    pub trees: usize,
    pub removed_trees: usize,
    pub foliage: usize,
    pub textures: usize,
    /// Übersprungene Einträge mit Grund.
    pub skipped: Vec<String>,
}

impl PlaceStats {
    pub fn add(&mut self, o: PlaceStats) {
        self.trees += o.trees;
        self.removed_trees += o.removed_trees;
        self.foliage += o.foliage;
        self.textures += o.textures;
        for s in o.skipped {
            if !self.skipped.contains(&s) {
                self.skipped.push(s);
            }
        }
    }

    pub fn text(&self) -> String {
        let mut parts = vec![format!("{} Objekt(e)", self.trees), format!("{} Foliage-Texel", self.foliage), format!("{} Textur-Texel", self.textures)];
        if self.removed_trees > 0 {
            parts.push(format!("{} Objekt(e) entfernt", self.removed_trees));
        }
        parts.join(", ")
    }
}

/// Lage der Bäume für die Abstandsprüfung, einmal je Strich bzw. Lauf aufgebaut.
#[derive(Default)]
pub struct TreeIndex {
    cells: HashMap<(i32, i32), Vec<(Vec2, f32)>>,
    max_spacing: f32,
    /// Quelle → (Dateiname in der i3d, fileId).
    files: HashMap<String, (String, u32)>,
    group: Option<NodeId>,
}

impl TreeIndex {
    const CELL: f32 = 8.0;

    fn cell(p: Vec2) -> (i32, i32) {
        ((p.x / Self::CELL).floor() as i32, (p.y / Self::CELL).floor() as i32)
    }

    fn insert(&mut self, p: Vec2, spacing: f32) {
        self.max_spacing = self.max_spacing.max(spacing);
        self.cells.entry(Self::cell(p)).or_default().push((p, spacing));
    }

    fn remove(&mut self, p: Vec2) {
        if let Some(c) = self.cells.get_mut(&Self::cell(p)) {
            c.retain(|(q, _)| q.distance_squared(p) > 1e-3);
        }
    }

    /// Genau hier steht schon einer.
    fn taken(&self, p: Vec2) -> bool {
        // Positionen stehen mit sechs Stellen in der i3d.
        let near = |c: &Vec<(Vec2, f32)>| c.iter().any(|(q, _)| q.distance_squared(p) < 1e-3);
        let (lo, hi) = (Self::cell(p - 0.05), Self::cell(p + 0.05));
        (lo.0..=hi.0).any(|x| (lo.1..=hi.1).any(|y| self.cells.get(&(x, y)).is_some_and(near)))
    }

    fn free(&self, p: Vec2, spacing: f32) -> bool {
        let r = (spacing + self.max_spacing) * 0.5;
        let (lo, hi) = (Self::cell(p - r), Self::cell(p + r));
        (lo.0..=hi.0).all(|x| {
            (lo.1..=hi.1).all(|y| self.cells.get(&(x, y)).is_none_or(|c| c.iter().all(|(q, s)| q.distance(p) >= (spacing + s) * 0.5)))
        })
    }
}

/// Zufallszahl zu einer Stelle, unabhängig von Pinsel und Reihenfolge.
pub(super) fn at(p: Vec2, seed: u32) -> f32 {
    let q = (p * 4.0).floor();
    hash01(q.x as i64, q.y as i64, seed)
}

/// Wie [`at`], aber einheitlich innerhalb unregelmäßiger Flecken der Größe `patch` (m). Jeder Fleck würfelt einmal,
/// deshalb stimmen die Anteile auch bei großen Flecken.
fn at_patch(p: Vec2, patch: f32, seed: u32) -> f32 {
    if patch < 0.5 {
        return at(p, seed);
    }
    let warp = |salt: u32| NoiseParams { seed: seed ^ salt, persistence: 0.5, frequency: 2.0 / patch, octaves: 2 }.sample(p) - 0.5;
    let q = p / patch + Vec2::new(warp(0x51ed), warp(0xa3c7)) * 0.8;
    let base = q.floor();
    let mut best = (f32::MAX, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (base.x as i64 + dx, base.y as i64 + dy);
            let c = Vec2::new(cx as f32 + hash01(cx, cy, seed ^ 1), cy as f32 + hash01(cx, cy, seed ^ 2));
            let d = c.distance_squared(q);
            if d < best.0 {
                best = (d, hash01(cx, cy, seed ^ 3));
            }
        }
    }
    best.1
}

/// Index in `shares` (kumuliert, Summe 1) zur Zufallszahl `u`.
fn pick(shares: &[f32], u: f32) -> usize {
    shares.iter().position(|&s| u < s).unwrap_or(shares.len() - 1)
}

fn cumulative<'a>(items: impl Iterator<Item = &'a Item>) -> Option<Vec<f32>> {
    let mut sum = 0.0;
    let mut out: Vec<f32> = items
        .map(|i| {
            sum += i.percent.max(0.0);
            sum
        })
        .collect();
    out.iter_mut().for_each(|s| *s /= sum);
    (sum > 1e-3).then_some(out)
}

impl RuleNoise {
    fn weight(&self, p: Vec2) -> f32 {
        let v = NoiseParams { seed: self.seed, persistence: 0.6, frequency: self.frequency, octaves: 8 }.sample(p);
        match self.clamped {
            true => (v * 255.0 < self.threshold) as u8 as f32,
            false => v,
        }
    }
}

/// Ausschnitt einer Maske.
struct Crop {
    map: RasterMap,
    rect: [usize; 4],
    data: Vec<u8>,
}

impl Crop {
    fn get(&self, p: Vec2) -> u8 {
        let [x0, y0, w, h] = self.rect;
        let Some((x, y)) = self.map.texel(p) else { return 0 };
        if x < x0 || y < y0 || x >= x0 + w || y >= y0 + h {
            return 0;
        }
        self.data[(y - y0) * w + x - x0]
    }
}

pub(super) fn rect_of(m: &RasterMap, min: Vec2, max: Vec2) -> Option<[usize; 4]> {
    let clamp = |v: f32, n: usize| (v.max(0.0) as usize).min(n);
    let (lo, hi) = ((min - m.min) / m.cell - m.offset, (max - m.min) / m.cell - m.offset);
    let (x0, y0) = (clamp(lo.x.floor(), m.width), clamp(lo.y.floor(), m.height));
    let (x1, y1) = (clamp(hi.x.ceil() + 1.0, m.width), clamp(hi.y.ceil() + 1.0, m.height));
    (x0 < x1 && y0 < y1).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// Terrain-Raster, Ausschnitt und erlaubte Texel darin.
type Allowed = (RasterMap, [usize; 4], Vec<bool>);

impl MapDocument {
    fn crop_plane(&mut self, file_id: u32, min: Vec2, max: Vec2) -> Result<Option<Crop>> {
        self.load_plane(file_id)?;
        let Some(geo) = self.terrain_geo() else { return Ok(None) };
        let img = self.plane(file_id).expect("geladen");
        let map = RasterMap::texels(geo, img.width(), img.height());
        let Some(rect) = rect_of(&map, min, max) else { return Ok(None) };
        let data = crate::planes::read_rect(img, rect).into_iter().map(|v| v as u8).collect();
        Ok(Some(Crop { map, rect, data }))
    }

    /// Texel von `size` in der Fläche, die Stärke, Neigung, Feldern und Blockmaske genügen.
    fn allowed(&mut self, area: &Area<'_>, size: (usize, usize), kind: Kind, slope: (f32, f32), o: &PlaceOptions, seed: u32) -> Result<Option<Allowed>> {
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain".into()))?;
        let m = RasterMap::texels(geo, size.0, size.1);
        let Some(rect) = rect_of(&m, area.min, area.max) else { return Ok(None) };
        let mask = self.filter_mask(&self.placement_filter(slope, o), &m, rect)?;
        let block = match self.block_mask().filter(|_| o.use_block_mask) {
            Some(id) => self.crop_plane(id, area.min, area.max)?,
            None => None,
        };
        let bit = lock_bit(kind) as u8;
        let [x0, y0, w, h] = rect;
        let test = |i: usize| {
            if mask.as_ref().is_some_and(|m| !m[i]) {
                return false;
            }
            let p = m.pos(x0 + i % w, y0 + i / w);
            let v = (area.weight)(p);
            v > 0.0 && at(p, seed ^ 0x3a11) < v && block.as_ref().is_none_or(|b| b.get(p) & bit == 0)
        };
        let ok = (0..w * h).into_par_iter().with_min_len(4096).map(test).collect();
        Ok(Some((m, rect, ok)))
    }

    fn placement_filter(&self, slope: (f32, f32), o: &PlaceOptions) -> PaintFilter {
        let ground = self.terrain_layers().and_then(|l| l.ground).filter(|_| o.skip_fields);
        let plane = ground.map(|g| {
            let (first, num) = g.channel(0);
            PlaneCondition { file_id: g.file_id, bits: vec![BitsMatch { first, num, value: 0 }], nonzero: false }
        });
        PaintFilter { slope: (slope.0 > 0.0 || slope.1 < 90.0).then_some(slope), on_layers: None, plane }
    }

    /// Platziert `preset` in der Fläche. `trees` hält über mehrere Aufrufe eines Strichs die belegten Plätze.
    /// Gehört in einen Strich ([`Self::begin_stroke`]), sonst entstehen mehrere Undo-Schritte.
    pub fn place_preset(&mut self, preset: &Preset, area: &Area<'_>, o: &PlaceOptions, trees: &mut TreeIndex) -> Result<PlaceStats> {
        let mut stats = PlaceStats::default();
        if preset.has(Kind::Texture) && !o.locked(Kind::Texture) {
            self.place_textures(preset, area, o, &mut stats)?;
        }
        if preset.has(Kind::Foliage) && !o.locked(Kind::Foliage) {
            self.place_foliage(preset, area, o, &mut stats)?;
        }
        if preset.has(Kind::Tree) && !o.locked(Kind::Tree) {
            self.place_trees(preset, area, o, trees, &mut stats)?;
        }
        Ok(stats)
    }

    fn place_textures(&mut self, p: &Preset, area: &Area<'_>, o: &PlaceOptions, stats: &mut PlaceStats) -> Result<()> {
        let layers = self.terrain_layers().unwrap_or_default();
        let mut targets: Vec<Vec<usize>> = Vec::new();
        for (_, i) in p.of(Kind::Texture) {
            let Source::Texture { name } = &i.source else { unreachable!() };
            let found: Vec<usize> = match layers.combined.iter().find(|c| &c.name == name) {
                Some(c) => c.layers.iter().filter_map(|n| layers.index_of(n)).collect(),
                None => layers.index_of(name).into_iter().collect(),
            };
            if found.is_empty() {
                stats.skipped.push(format!("Textur „{name}“ fehlt in der Map"));
            }
            targets.push(found);
        }
        let Some(shares) = cumulative(p.of(Kind::Texture).map(|(_, i)| i)) else { return Ok(()) };
        let w = self.terrain_weights().ok_or_else(|| SceneError::Invalid("Textur-Weights noch nicht geladen".into()))?;
        let size = (w.width, w.height);
        let seed = p.seed.wrapping_mul(0x9e37_79b9) ^ 0x7e87;
        let Some((m, rect, ok)) = self.allowed(area, size, Kind::Texture, p.slope, o, seed)? else { return Ok(()) };
        let (density, patch) = (p.density[Kind::Texture as usize] / 100.0, p.patch[Kind::Texture as usize]);
        let [x0, y0, rw, _] = rect;
        const NONE: u8 = u8::MAX;
        let choose = |(i, &ok): (usize, &bool)| {
            let pos = m.pos(x0 + i % rw, y0 + i / rw);
            if !ok || at(pos, seed ^ 0xd1) >= density {
                return NONE;
            }
            let k = pick(&shares, at_patch(pos, patch, seed));
            let layers = &targets[k];
            if layers.is_empty() {
                return NONE;
            }
            layers[variant(pos, layers.len(), layers[0] as u32 * 7919 + 17)] as u8
        };
        let chosen: Vec<u8> = ok.par_iter().enumerate().with_min_len(4096).map(choose).collect();
        stats.textures += self.edit_weights("Prozedurale Platzierung", rect, |pw, _| {
            for (i, &l) in chosen.iter().enumerate().filter(|(_, &l)| l != NONE) {
                let t = (y0 + i / rw) * pw.width + x0 + i % rw;
                pw.indices[t] = [l, 0, 0, 0];
                pw.weights[t] = [255, 0, 0, 0];
            }
        })?;
        Ok(())
    }

    fn place_foliage(&mut self, p: &Preset, area: &Area<'_>, o: &PlaceOptions, stats: &mut PlaceStats) -> Result<()> {
        let defs = self.plane_defs();
        let mut targets: Vec<Option<(u32, u32)>> = Vec::new();
        for (_, i) in p.of(Kind::Foliage) {
            let found = match &i.source {
                Source::Foliage { name, state } => {
                    let v = foliage_value(&defs, name, *state).map(|(d, v)| (d.file_id, v));
                    if v.is_none() {
                        stats.skipped.push(format!("Foliage „{name}“ mit Zustand {state} fehlt in der Map"));
                    }
                    v
                }
                Source::Other { object } => {
                    stats.skipped.push(format!("„{object}“ platziert nur der GIANTS Editor"));
                    None
                }
                _ => unreachable!(),
            };
            targets.push(found);
        }
        let Some(shares) = cumulative(p.of(Kind::Foliage).map(|(_, i)| i)) else { return Ok(()) };
        let mut planes: Vec<u32> = targets.iter().flatten().map(|t| t.0).collect();
        planes.sort_unstable();
        planes.dedup();
        let seed = p.seed.wrapping_mul(0x9e37_79b9) ^ 0xf01a;
        let (density, patch) = (p.density[Kind::Foliage as usize] / 100.0, p.patch[Kind::Foliage as usize]);
        for file_id in planes {
            self.load_plane(file_id)?;
            let img = self.plane(file_id).expect("geladen");
            let size = (img.width(), img.height());
            let num = defs.iter().find(|d| d.file_id == file_id).map_or(1, |d| d.num_channels.max(1));
            let Some((m, rect, ok)) = self.allowed(area, size, Kind::Foliage, p.slope, o, seed)? else { continue };
            let [x0, y0, rw, _] = rect;
            // `None` = Texel nicht anfassen
            let choose = |(i, &ok): (usize, &bool)| {
                if !ok {
                    return None;
                }
                let pos = m.pos(x0 + i % rw, y0 + i / rw);
                let mine = (at(pos, seed ^ 0xd1) < density).then(|| targets[pick(&shares, at_patch(pos, patch, seed))]).flatten().filter(|t| t.0 == file_id);
                mine.map(|t| t.1).or(o.replace_foliage.then_some(0))
            };
            let chosen: Vec<Option<u32>> = ok.par_iter().enumerate().with_min_len(4096).map(choose).collect();
            stats.foliage += self.edit_plane(file_id, "Prozedurale Platzierung", rect, |img, _| {
                for (i, v) in chosen.iter().enumerate().filter_map(|(i, v)| Some((i, (*v)?))) {
                    img.set_bits(x0 + i % rw, y0 + i / rw, 0, num, v);
                }
            })?;
        }
        Ok(())
    }

    // -------------------------------------------------------------- Bäume

    /// Dateiname eines Baums für die i3d; Dateien außerhalb von Spiel und Mod werden neben die Map kopiert.
    pub(super) fn install_tree(&self, file: &str) -> Result<String> {
        let path = self.resolve_path(file);
        if !path.is_file() {
            return Err(SceneError::Invalid(format!("{file} gibt es nicht")));
        }
        if !Path::new(file).is_absolute() {
            return Ok(file.to_string());
        }
        let inside = |dir: &Path| crate::paths::contains(dir, &path);
        let project = self.path().and_then(crate::asset_catalog::project_dir);
        if inside(&self.path_config().data_dir) || project.as_deref().is_some_and(inside) {
            return Ok(self.portable_filename(&self.base_dir(), &path, self));
        }
        if self.path().is_none() {
            return Err(SceneError::Invalid("Bitte zuerst die Map speichern: Eigene Objekte werden neben die Map kopiert".into()));
        }
        let target = self.base_dir().join(crate::asset_catalog::INSTALL_DIR);
        let installed = crate::asset_files::install(&path, &target, self.path_config())?;
        Ok(self.portable_filename(&self.base_dir(), &installed.file, self))
    }

    /// Belegte Plätze: alle Baum-Referenzen der Map und alles in der Zielgruppe.
    pub fn tree_index(&self, o: &PlaceOptions, presets: &[&Preset]) -> TreeIndex {
        let mut index = TreeIndex { group: self.placement_group(&o.target), ..Default::default() };
        let known: HashMap<&str, f32> = presets
            .iter()
            .flat_map(|p| p.of(Kind::Tree))
            .filter_map(|(_, i)| match &i.source {
                Source::Tree { file } => Some((file.as_str(), i.spacing)),
                _ => None,
            })
            .collect();
        for n in self.nodes_of_kind(NodeKind::ReferenceNode) {
            let Some(f) = self.reference_file(n) else { continue };
            let known = known.get(f.filename.as_str()).copied();
            if known.is_none() && !f.filename.contains("/trees/") && (index.group.is_none() || self.parent(n) != index.group) {
                continue;
            }
            if let Some(m) = self.world_matrix(n) {
                index.insert(Vec2::new(m.w_axis.x, m.w_axis.z), known.unwrap_or_else(|| default_spacing(&f.filename)));
            }
        }
        index
    }

    fn placement_group(&self, name: &str) -> Option<NodeId> {
        self.find_nodes(|n| self.tag(n) == "TransformGroup" && self.name(n) == name).into_iter().next()
    }

    fn ensure_group(&mut self, o: &PlaceOptions, trees: &mut TreeIndex) -> Result<NodeId> {
        if let Some(g) = trees.group.filter(|&g| self.is_node(g)) {
            return Ok(g);
        }
        let name = if o.target.trim().is_empty() { TARGET_GROUP } else { o.target.trim() };
        let g = match self.placement_group(name) {
            Some(g) => g,
            None => {
                let attrs = vec![("name".to_string(), name.to_string())];
                let out = self.execute(Command::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs })?;
                out.created.expect("CreateNode legt einen Node an")
            }
        };
        trees.group = Some(g);
        Ok(g)
    }

    fn place_trees(&mut self, p: &Preset, area: &Area<'_>, o: &PlaceOptions, trees: &mut TreeIndex, stats: &mut PlaceStats) -> Result<()> {
        let items: Vec<&Item> = p.of(Kind::Tree).map(|(_, i)| i).collect();
        let Some(shares) = cumulative(items.iter().copied()) else { return Ok(()) };
        let density = p.density[Kind::Tree as usize] / 100.0;
        let seed = p.seed.wrapping_mul(0x9e37_79b9) ^ 0x73ee;
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain".into()))?;
        let half = Vec2::splat(geo.size * 0.5);
        let center = Vec2::new(geo.origin.x, geo.origin.z);
        let (min, max) = (area.min.max(center - half), area.max.min(center + half));
        if min.x >= max.x || min.y >= max.y {
            return Ok(());
        }
        // Felder und Neigung in 1-m-Texeln, am Baum selbst fein genug
        let n = (geo.size.round() as usize).max(1);
        let raster = RasterMap::texels(geo, n, n);
        let mask = match rect_of(&raster, min, max) {
            Some(r) => self.filter_mask(&self.placement_filter(p.slope, o), &raster, r)?.map(|m| (r, m)),
            None => return Ok(()),
        };
        let block = match self.block_mask().filter(|_| o.use_block_mask) {
            Some(id) => self.crop_plane(id, min, max)?,
            None => None,
        };
        let allowed = |q: Vec2| {
            let v = (area.weight)(q);
            v > 0.0
                && at(q, seed ^ 0x3a11) < v
                && block.as_ref().is_none_or(|b| b.get(q) & LOCK_TREES as u8 == 0)
                && mask.as_ref().is_none_or(|([x0, y0, w, h], m)| {
                    raster.texel(q).is_some_and(|(x, y)| x >= *x0 && y >= *y0 && x < x0 + w && y < y0 + h && m[(y - y0) * w + x - x0])
                })
        };
        let total: f32 = items.iter().map(|i| i.percent.max(0.0)).sum();
        let patch = p.patch[Kind::Tree as usize];
        // Bäume je m², bei denen alle Arten mit ihrem Anteil nebeneinander Platz haben
        let per_area = PACKING / items.iter().map(|i| i.percent.max(0.0) / total * i.spacing.max(0.1).powi(2)).sum::<f32>();
        // Große zuerst: In die Lücken passen kleine immer noch, umgekehrt nicht.
        let mut order: Vec<usize> = (0..items.len()).filter(|&k| items[k].percent > 0.0).collect();
        order.sort_by(|&a, &b| items[b].spacing.total_cmp(&items[a].spacing));
        let mut placed: Vec<(usize, Vec2, f32, f32)> = Vec::new();
        for k in order {
            // Jede Art hat ihr eigenes Raster mit genau einem Baum je Zelle, so stimmen die Anteile.
            let spacing = items[k].spacing.max(0.1);
            let share = if patch >= 0.5 { PACKING / (spacing * spacing) } else { per_area * items[k].percent / total };
            let cell = share.recip().sqrt();
            let s = seed ^ (k as u32 + 1).wrapping_mul(0x85eb_ca6b);
            let (lo, hi) = ((min / cell).floor(), (max / cell).floor());
            for cy in lo.y as i64..=hi.y as i64 {
                for cx in lo.x as i64..=hi.x as i64 {
                    if hash01(cx, cy, s ^ 1) >= density {
                        continue;
                    }
                    let spots: [Vec2; TREE_TRIES] = std::array::from_fn(|t| {
                        let s = s ^ ((t as u32 + 1) << 8);
                        Vec2::new(cx as f32 + hash01(cx, cy, s), cy as f32 + hash01(cx, cy, s ^ 2)) * cell
                    });
                    // Schon früher (anderer Abdruck, anderer Strich) besetzt
                    if spots.iter().any(|&q| trees.taken(q)) {
                        continue;
                    }
                    let fits = |q: &Vec2| {
                        q.cmpge(min).all() && q.cmple(max).all() && (patch < 0.5 || pick(&shares, at_patch(*q, patch, seed)) == k) && trees.free(*q, spacing) && allowed(*q)
                    };
                    let Some(&q) = spots.iter().find(|q| fits(q)) else { continue };
                    trees.insert(q, spacing);
                    placed.push((k, q, hash01(cx, cy, s ^ 4), hash01(cx, cy, s ^ 5)));
                }
            }
        }
        self.create_trees(&items, placed, o, trees, stats)
    }

    /// Setzt an jeden Punkt genau einen Baum, die Art nach den Anteilen des Presets. Ohne Rücksicht auf Dichte, Abstand
    /// und Sperren: Wo etwas steht, bestimmt der Aufrufer.
    pub fn place_trees_at(&mut self, preset: &Preset, points: &[Vec2], o: &PlaceOptions, trees: &mut TreeIndex) -> Result<PlaceStats> {
        let mut stats = PlaceStats::default();
        let items: Vec<&Item> = preset.of(Kind::Tree).map(|(_, i)| i).collect();
        let Some(shares) = cumulative(items.iter().copied()) else { return Ok(stats) };
        let seed = preset.seed.wrapping_mul(0x9e37_79b9) ^ 0x73ee;
        let place = |&q: &Vec2| (pick(&shares, at(q, seed ^ 3)), q, at(q, seed ^ 4), at(q, seed ^ 5));
        let placed: Vec<_> = points.iter().map(place).collect();
        placed.iter().for_each(|t| trees.insert(t.1, items[t.0].spacing));
        self.create_trees(&items, placed, o, trees, &mut stats)?;
        Ok(stats)
    }

    /// Legt die Referenzen an; `placed`: Eintrag, Punkt und zwei Zufallszahlen für Drehung und Größe.
    fn create_trees(&mut self, items: &[&Item], placed: Vec<(usize, Vec2, f32, f32)>, o: &PlaceOptions, trees: &mut TreeIndex, stats: &mut PlaceStats) -> Result<()> {
        if placed.is_empty() {
            return Ok(());
        }
        // Dateien eintragen; was fehlt, überspringen
        let mut files: Vec<Option<(String, u32)>> = Vec::new();
        for (k, i) in items.iter().enumerate() {
            let Source::Tree { file } = &i.source else { unreachable!() };
            if !placed.iter().any(|t| t.0 == k) {
                files.push(None);
                continue;
            }
            if !trees.files.contains_key(file) {
                match self.install_tree(file) {
                    Ok(name) => {
                        let id = self.ensure_file(&name)?;
                        trees.files.insert(file.clone(), (name, id));
                    }
                    Err(e) => stats.skipped.push(e.to_string()),
                }
            }
            files.push(trees.files.get(file).cloned());
        }
        let group = self.ensure_group(o, trees)?;
        let inverse = self.world_matrix(group).unwrap_or(Mat4::IDENTITY).inverse();
        let mut nodes = Vec::with_capacity(placed.len());
        {
            let heights = self.terrain_heights().ok_or_else(|| SceneError::Invalid("keine Heightmap geladen".into()))?;
            for (k, q, turn, size) in placed {
                let (Some((name, id)), Some(y)) = (&files[k], heights.height(q)) else {
                    trees.remove(q);
                    continue;
                };
                let local = inverse.transform_point3(Vec3::new(q.x, y, q.y));
                let stem = name.rsplit('/').next().unwrap_or(name);
                let mut attrs = vec![
                    ("name".to_string(), stem.strip_suffix(".i3d").unwrap_or(stem).to_string()),
                    ("translation".into(), fmt_vec3(local)),
                    ("rotation".into(), format!("0 {} 0", fmt_g((turn - 0.5) * 360.0))),
                ];
                let i = items[k];
                let scale = i.scale_min + (i.scale_max - i.scale_min) * size;
                if (scale - 1.0).abs() > 1e-3 {
                    attrs.push(("scale".into(), fmt_vec3(Vec3::splat(scale))));
                }
                attrs.push(("referenceId".into(), id.to_string()));
                nodes.push(NewNode { parent: NewParent::Node(Some(group)), tag: "ReferenceNode".into(), attrs });
            }
        }
        stats.trees += self.create_nodes("Prozedurale Platzierung", &nodes)?.len();
        Ok(())
    }

    // -------------------------------------------------------------- Entfernen

    /// Entfernt in der Fläche, was `presets` platzieren: Foliage ihrer Typen und alles in der Zielgruppe. Bodentexturen
    /// bleiben, dort gibt es kein „leer“.
    pub fn clear_placed(&mut self, presets: &[&Preset], area: &Area<'_>, o: &PlaceOptions, trees: &mut TreeIndex) -> Result<PlaceStats> {
        let mut stats = PlaceStats::default();
        if presets.iter().any(|p| p.has(Kind::Foliage)) && !o.locked(Kind::Foliage) {
            let defs = self.plane_defs();
            // (Plane, Typbits, Typindex)
            let mut types: Vec<(u32, u32, u32)> = Vec::new();
            for (_, i) in presets.iter().flat_map(|p| p.of(Kind::Foliage)) {
                if let Source::Foliage { name, .. } = &i.source {
                    if let Some((d, v)) = foliage_value(&defs, name, 1) {
                        types.push((d.file_id, d.type_index_channels, v & terrain::grid::bit_mask(d.type_index_channels)));
                    }
                }
            }
            let mut planes: Vec<u32> = types.iter().map(|t| t.0).collect();
            planes.sort_unstable();
            planes.dedup();
            for file_id in planes {
                self.load_plane(file_id)?;
                let img = self.plane(file_id).expect("geladen");
                let size = (img.width(), img.height());
                let num = defs.iter().find(|d| d.file_id == file_id).map_or(1, |d| d.num_channels.max(1));
                let Some((_, rect, ok)) = self.allowed(area, size, Kind::Foliage, (0.0, 90.0), o, 0x51)? else { continue };
                let [x0, y0, rw, _] = rect;
                let mine = |v: u32| v != 0 && types.iter().any(|t| t.0 == file_id && v & terrain::grid::bit_mask(t.1) == t.2);
                stats.foliage += self.edit_plane(file_id, "Platzierung entfernen", rect, |img: &mut PlaneImage, _| {
                    for i in ok.iter().enumerate().filter(|(_, &ok)| ok).map(|(i, _)| i) {
                        let (x, y) = (x0 + i % rw, y0 + i / rw);
                        if mine(img.get_bits(x, y, 0, num)) {
                            img.set_bits(x, y, 0, num, 0);
                        }
                    }
                })?;
            }
        }
        if !o.locked(Kind::Tree) {
            let Some(group) = trees.group.filter(|&g| self.is_node(g)) else { return Ok(stats) };
            let inside = |q: Vec2| q.cmpge(area.min).all() && q.cmple(area.max).all() && (area.weight)(q) > 0.0;
            let hit: Vec<(NodeId, Vec2)> = self
                .children_iter(group)
                // Selbst angelegte Untergruppen mit Inhalt bleiben stehen.
                .filter(|&n| self.kind(n) == NodeKind::ReferenceNode || self.children_iter(n).next().is_none())
                .filter_map(|n| self.world_matrix(n).map(|m| (n, Vec2::new(m.w_axis.x, m.w_axis.z))))
                .filter(|&(_, q)| inside(q))
                .collect();
            if !hit.is_empty() {
                hit.iter().for_each(|&(_, q)| trees.remove(q));
                stats.removed_trees += hit.len();
                self.execute(Command::DeleteNodes { nodes: hit.into_iter().map(|h| h.0).collect() })?;
            }
        }
        Ok(stats)
    }

    // -------------------------------------------------------------- Regeln

    /// Führt Regeln der Reihe nach aus, optional nur im Rechteck `within` (x/z, von–bis).
    ///
    /// `clear`: vorher wie der GE („Autoclear“) in allen Masken aufräumen. Foliage und Bäume, die diese Regeln
    /// platzieren, verschwinden damit auch dort, wo die Maske inzwischen kleiner ist (nur ohne `within`).
    ///
    /// Regeln mit eigenem Skript laufen über `python` und nur ohne `within`, ein Skript sieht immer die ganze Maske.
    pub fn run_placement_rules(
        &mut self, rules: &[Rule], o: &PlaceOptions, within: Option<(Vec2, Vec2)>, clear: bool, trees: &mut TreeIndex, mut python: Option<ScriptRunner<'_>>,
    ) -> Result<PlaceStats> {
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain".into()))?;
        let half = Vec2::splat(geo.size * 0.5);
        let center = Vec2::new(geo.origin.x, geo.origin.z);
        let (min, max) = within.unwrap_or((center - half, center + half));
        let given = o.clone();
        // Regeln überlagern sich, jede darf nur ihre eigenen Texel setzen.
        let o = PlaceOptions { replace_foliage: false, ..o.clone() };
        let masks: HashMap<String, u32> = self.placement_masks().into_iter().map(|m| (m.name, m.file_id)).collect();
        let mut stats = PlaceStats::default();
        let mut run: Vec<(&Rule, Crop)> = Vec::new();
        for r in rules.iter().filter(|r| r.enabled && !r.child) {
            if let RuleScript::GeOnly(script) = &r.script {
                stats.skipped.push(format!("Regel „{}“: {script} läuft nur im GIANTS Editor", r.preset.name));
                continue;
            }
            if r.python.is_some() && within.is_some() {
                continue;
            }
            let Some(&id) = masks.get(&r.mask) else {
                stats.skipped.push(format!("Regel „{}“: Maske „{}“ fehlt", r.preset.name, r.mask));
                continue;
            };
            if let Some(crop) = self.crop_plane(id, min, max)? {
                run.push((r, crop));
            }
        }
        if clear {
            let scatter: Vec<&(&Rule, Crop)> = run.iter().filter(|(r, _)| r.script == RuleScript::Scatter).collect();
            let presets: Vec<&Preset> = scatter.iter().map(|(r, _)| &r.preset).collect();
            let weight = |p: Vec2| scatter.iter().any(|(_, c)| c.get(p) > 0) as u8 as f32;
            let mut o = o.clone();
            if !scatter.iter().any(|(r, _)| r.preset.has(Kind::Tree) || r.python.is_some()) {
                o.locks |= LOCK_TREES;
            }
            stats.add(self.clear_placed(&presets, &Area { min, max, weight: &weight }, &o, trees)?);
        }
        for (r, crop) in &run {
            if let Some(file) = &r.python {
                let Some(run) = python.as_mut() else {
                    stats.skipped.push(format!("Regel „{}“: {file} braucht Python", r.preset.name));
                    continue;
                };
                let children = |m: &Self, g: Option<NodeId>| g.filter(|&g| m.is_node(g)).map_or(0, |g| m.children_iter(g).count());
                let before = children(self, self.placement_group(&o.target));
                run(self, r, &given).map_err(|e| SceneError::Invalid(format!("Regel „{}“, {file}: {e}", r.preset.name)))?;
                // Das Skript darf überall etwas gesetzt oder gelöscht haben.
                *trees = self.tree_index(&o, &[&r.preset]);
                stats.trees += children(self, trees.group).saturating_sub(before);
                continue;
            }
            let weight = |p: Vec2| {
                let v = crop.get(p) as f32 / 255.0;
                if v > 0.0 { v * r.noise.map_or(1.0, |n| n.weight(p)) } else { 0.0 }
            };
            let area = Area { min, max, weight: &weight };
            match r.script {
                RuleScript::Scatter => stats.add(self.place_preset(&r.preset, &area, &o, trees)?),
                RuleScript::ClearFoliage | RuleScript::ClearAll => {
                    // Alle Foliage der Map, wie `ppClearFoliageInMask`
                    let all = Preset {
                        items: self.plane_defs().into_iter().flat_map(|d| d.foliage_types).map(|name| Item::new(Source::Foliage { name, state: 1 })).collect(),
                        ..Default::default()
                    };
                    let mut o = o.clone();
                    if r.script == RuleScript::ClearFoliage {
                        o.locks |= LOCK_TREES;
                    }
                    stats.add(self.clear_placed(&[&all], &area, &o, trees)?);
                }
                RuleScript::GeOnly(_) => unreachable!("oben aussortiert"),
            }
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_covers_the_way_between_two_frames() {
        let brush = crate::brush::Brush { center: Vec2::ZERO, radius: 2.0, hardness: 1.0, opacity: 1.0, shape: crate::brush::BrushShape::Round };
        let c = Capsule { brush, from: Vec2::ZERO, to: Vec2::new(20.0, 0.0) };
        assert_eq!((c.weight(Vec2::new(10.0, 1.5)), c.weight(Vec2::new(10.0, 2.5)), c.weight(Vec2::new(23.0, 0.0))), (1.0, 0.0, 0.0));
        assert_eq!(c.bounds(), (Vec2::splat(-2.0), Vec2::new(22.0, 2.0)));
    }

    #[test]
    fn patches_keep_the_shares_and_form_connected_spots() {
        for patch in [0.0, 6.0] {
            let n = 400;
            let v: Vec<bool> = (0..n * n).map(|i| at_patch(Vec2::new((i % n) as f32 + 0.5, (i / n) as f32 + 0.5), patch, 7) < 0.3).collect();
            let share = v.iter().filter(|&&b| b).count() as f32 / v.len() as f32;
            assert!((share - 0.3).abs() < 0.03, "Flecken {patch} m: {share}");
            let same = (0..n * n - 1).filter(|&i| v[i] == v[i + 1]).count() as f32 / v.len() as f32;
            // zufällig: 0,3² + 0,7² = 0,58
            assert!(if patch > 0.0 { same > 0.85 } else { same < 0.62 }, "Flecken {patch} m: Nachbarn gleich {same}");
        }
    }
}
