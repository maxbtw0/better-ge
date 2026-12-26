//! Foliage: Instanzen aus den Density Maps (GDM) im Kamera-Umkreis erzeugen – CPU-Teil (ohne GPU, testbar).
//!
//! Ansatz (siehe `docs/format/foliage.md`, „Darstellung im Editor“):
//! - Die Welt ist in Zellen (`cellSize · graphicsCellScale`, mapUS 16 m) geteilt. Zellen im Umkreis
//!   (größte Sichtweite × Faktor) werden **inkrementell** erzeugt (nächste zuerst, Zeitbudget pro Frame) und
//!   verworfen, wenn sie aus dem Umkreis fallen.
//! - Je Zustand liegen die Blöcke auf einem welt-festen Raster (Abstand `1/numBlocksPerUnit` bzw.
//!   `plantSeparation`). Jitter, Drehung, Größe und Shape-Variante kommen aus einem Hash von (Layer, Typ, Zustand,
//!   Rasterindex) → gleiche Zelle = gleiche Instanzen, unabhängig von Kamera und Erzeugungsreihenfolge.
//! - Ein Block entsteht, wenn der Density-Map-Texel an seiner (gejitterten) Position diesen Typ/Zustand trägt.
//! - Höhe = gerenderte Terrain-Oberfläche bei voller Auflösung ([`TerrainData::surface_height_local`], Stride 1;
//!   im Foliage-Umkreis zeichnet das Terrain-LOD ohnehin Stride 1).
//! - Sichtbarkeit pro Frame ([`FoliageField::build_visible`]): Zellen gegen das Frustum, pro Instanz LOD-Wahl über
//!   die xz-Distanz (wie GIANTS `lodViewpointToBlockDistance`); im Ausblendbereich landet eine Instanz in beiden
//!   LODs, der Shader überblendet per Dithering.

use ::terrain::grid::bit_mask;
use std::collections::HashMap;
use std::sync::Arc;

use glam::{Vec2, Vec3};

use crate::culling::Frustum;
use crate::renderer::MeshId;
use crate::terrain::TerrainData;

/// Density Map einer `FoliageMultiLayer` (Pixelwerte, zeilenweise, Zeile 0 = −z).
#[derive(Clone, Debug)]
pub struct DensityMap {
    pub size: u32,
    pub data: Arc<Vec<u16>>,
    /// Untere Bits = Typindex (0 = Einzeltyp-Layer: Pixel = Zustand).
    pub type_bits: u32,
}

impl DensityMap {
    pub fn get(&self, x: u32, z: u32) -> u16 {
        self.data[(z * self.size + x) as usize]
    }
}

/// Wirksame Werte eines Zustands (aus der Foliage-XML).
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageStateDesc {
    /// Blockabstand (m) in x/z.
    pub spacing: [f32; 2],
    pub width: f32,
    pub height: f32,
    pub width_variance: f32,
    pub height_variance: f32,
    pub horizontal_position_variance: f32,
    /// (Gewicht, Gruppe) je `foliageShape`.
    pub shapes: Vec<(f32, u32)>,
}

/// Ein `foliageLayer` (Bitfeld der Zustandsbits).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoliageSubLayer {
    pub channel_offset: u32,
    pub num_channels: u32,
    /// Index = Zustandswert − 1; `None` = Zustand ohne Shapes.
    pub states: Vec<Option<FoliageStateDesc>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoliageTypeDesc {
    pub name: String,
    pub sublayers: Vec<FoliageSubLayer>,
}

/// Eine Density Map mit ihren Typen (Index = Typindex − 1).
#[derive(Clone, Debug)]
pub struct FoliageMapLayer {
    pub density: DensityMap,
    /// GDM-Datei (Zuordnung bei Änderungen der Density Map im Editor).
    pub source: Option<std::path::PathBuf>,
    pub types: Vec<Option<FoliageTypeDesc>>,
}

/// Ein Teil (Subset) eines LOD-Meshes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliagePart {
    pub mesh: MeshId,
    /// Index in die Materialtabelle des Renderers.
    pub material: u32,
}

/// Ein LOD einer Shape-Variante.
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageLodDesc {
    pub view_distance: f32,
    pub blend_out: f32,
    /// Leer, solange die Shape-Datei noch lädt.
    pub parts: Vec<FoliagePart>,
}

/// Eine Shape-Variante (`foliageShape`) mit ihren LODs; Instanzen verweisen per Index darauf.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoliageGroup {
    pub lods: Vec<FoliageLodDesc>,
}

impl FoliageGroup {
    pub fn max_distance(&self) -> f32 {
        self.lods.last().map_or(0.0, |l| l.view_distance)
    }
}

/// Alles, was die Generierung braucht.
#[derive(Clone, Debug)]
pub struct FoliageDesc {
    /// Kantenlänge der Density Maps in m (= Terrain, lokal zentriert um den Ursprung).
    pub terrain_size: f32,
    pub cell_size: f32,
    pub layers: Vec<FoliageMapLayer>,
    pub groups: Vec<FoliageGroup>,
}

/// Eine Foliage-Instanz (GPU-Layout `struct FoliageInstance` in `foliage.wgsl`, 32 Byte).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FoliageInstance {
    /// Weltposition (Fußpunkt auf dem Terrain).
    pub pos: [f32; 3],
    /// Drehung um Y (rad).
    pub yaw: f32,
    pub width: f32,
    pub height: f32,
    pub group: u32,
    /// Zufallswert 0..1 (frei für Shader-Variation).
    pub rand: f32,
}

// ---------------------------------------------------------------------------------------------- Hash

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Deterministische Zufallsfolge für einen Block.
struct Rng(u64);

impl Rng {
    fn new(key: [u64; 3]) -> Rng {
        Rng(splitmix(splitmix(splitmix(key[0]) ^ key[1]) ^ key[2]))
    }
    /// 0..1
    fn next(&mut self) -> f32 {
        self.0 = splitmix(self.0);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

// ---------------------------------------------------------------------------------------------- Generierung

/// Kombination, die in einer Zelle vorkommt: (Typindex, Sublayer, Zustandswert).
type Combo = (u32, u32, u32);

impl FoliageDesc {
    /// Größte Sichtweite aller Gruppen (m, ohne Faktor).
    pub fn max_view_distance(&self) -> f32 {
        self.groups.iter().map(FoliageGroup::max_distance).fold(0.0, f32::max)
    }

    /// Texel einer lokalen Position (`None` außerhalb). Texel `i` deckt `[i, i+1) · size/N` ab [H].
    fn texel(&self, d: &DensityMap, x: f32, z: f32) -> Option<(u32, u32)> {
        let half = self.terrain_size * 0.5;
        let n = d.size as f32;
        let (u, v) = ((x + half) / self.terrain_size * n, (z + half) / self.terrain_size * n);
        (u >= 0.0 && v >= 0.0 && u < n && v < n).then_some((u as u32, v as u32))
    }

    /// Zerlegt einen Pixelwert in die Kombinationen (Typ, Sublayer, Zustand) mit Shapes.
    fn combos_of(&self, layer: &FoliageMapLayer, v: u16, out: &mut Vec<Combo>) {
        if v == 0 {
            return;
        }
        let v = v as u32;
        let tb = layer.density.type_bits;
        let (ty, state_bits) = if tb > 0 { (v & bit_mask(tb), v >> tb) } else { (1, v) };
        let Some(Some(t)) = ty.checked_sub(1).and_then(|i| layer.types.get(i as usize)) else { return };
        for (si, sl) in t.sublayers.iter().enumerate() {
            let sv = (state_bits >> sl.channel_offset) & bit_mask(sl.num_channels.min(16));
            if sv > 0 && sl.states.get(sv as usize - 1).is_some_and(|s| s.as_ref().is_some_and(|s| !s.shapes.is_empty())) {
                out.push((ty, si as u32, sv));
            }
        }
    }

    /// Instanzen einer Zelle (Zellindex in lokalen Terrain-Koordinaten, Zelle `c` deckt `[c, c+1) · cell_size`).
    pub fn generate_cell(&self, terrain: &TerrainData, cell: (i32, i32), out: &mut Vec<FoliageInstance>) {
        let cs = self.cell_size;
        let (x0, z0) = (cell.0 as f32 * cs, cell.1 as f32 * cs);
        let (x1, z1) = (x0 + cs, z0 + cs);
        let mut combos = Vec::new();
        for (li, layer) in self.layers.iter().enumerate() {
            let d = &layer.density;
            // Texel der Zelle + 1 Texel Rand (Jitter reicht über die Zellgrenze)
            let ts = self.terrain_size / d.size as f32;
            let half = self.terrain_size * 0.5;
            let t = |v: f32| ((v + half) / ts).floor() as i64;
            let (tx0, tx1) = ((t(x0) - 1).max(0), (t(x1) + 1).min(d.size as i64 - 1));
            let (tz0, tz1) = ((t(z0) - 1).max(0), (t(z1) + 1).min(d.size as i64 - 1));
            if tx0 > tx1 || tz0 > tz1 {
                continue;
            }
            combos.clear();
            let mut last = u16::MAX;
            for tz in tz0..=tz1 {
                for tx in tx0..=tx1 {
                    let v = d.get(tx as u32, tz as u32);
                    if v != last {
                        self.combos_of(layer, v, &mut combos);
                        last = v;
                    }
                }
            }
            combos.sort_unstable();
            combos.dedup();
            let mut here = Vec::new();
            for &(ty, si, sv) in &combos {
                let Some(Some(t)) = layer.types.get(ty as usize - 1) else { continue };
                let Some(Some(st)) = t.sublayers.get(si as usize).and_then(|s| s.states.get(sv as usize - 1)) else { continue };
                let total: f32 = st.shapes.iter().map(|s| s.0).sum();
                let [sx, sz] = st.spacing;
                let (i0, i1) = ((x0 / sx).ceil() as i64, (x1 / sx).ceil() as i64);
                let (j0, j1) = ((z0 / sz).ceil() as i64, (z1 / sz).ceil() as i64);
                let key = ((li as u64) << 48) ^ ((ty as u64) << 32) ^ ((si as u64) << 16) ^ sv as u64;
                let hpv = st.horizontal_position_variance;
                for j in j0..j1 {
                    for i in i0..i1 {
                        let mut r = Rng::new([key, i as u64, j as u64]);
                        let px = i as f32 * sx + (r.next() - 0.5) * 2.0 * hpv * sx;
                        let pz = j as f32 * sz + (r.next() - 0.5) * 2.0 * hpv * sz;
                        let Some((tx, tz)) = self.texel(d, px, pz) else { continue };
                        here.clear();
                        self.combos_of(layer, d.get(tx, tz), &mut here);
                        if !here.contains(&(ty, si, sv)) {
                            continue;
                        }
                        let Some(h) = terrain.surface_height_local(px, pz, 1) else { continue };
                        // Shape-Variante nach Gewicht
                        let mut pick = r.next() * total;
                        let mut group = st.shapes[0].1;
                        for &(w, g) in &st.shapes {
                            group = g;
                            if pick < w {
                                break;
                            }
                            pick -= w;
                        }
                        // Größe: Mittelwert width/height, Streuung ±variance/2 [H]
                        let width = st.width * (1.0 + st.width_variance * (r.next() - 0.5));
                        let height = st.height * (1.0 + st.height_variance * (r.next() - 0.5));
                        let yaw = r.next() * std::f32::consts::TAU;
                        let pos = terrain.model.transform_point3(Vec3::new(px, h, pz));
                        out.push(FoliageInstance { pos: pos.to_array(), yaw, width, height, group, rand: r.next() });
                    }
                }
            }
        }
    }
}

/// Pfadvergleich ohne Groß-/Kleinschreibung und Trennzeichen-Unterschiede (Windows).
fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    let k = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    k(a) == k(b)
}

// ---------------------------------------------------------------------------------------------- Zellen

/// Zellen-Verwaltung: welche Zellen erzeugt sind, wo ihre Instanzen im GPU-Puffer liegen.
pub struct Cell {
    pub instances: Vec<FoliageInstance>,
    /// Vorkommende Gruppen (sortiert, ohne Wiederholung).
    pub groups: Vec<u32>,
    /// Erster Slot im Instanzpuffer.
    pub offset: u32,
    pub min_y: f32,
    pub max_y: f32,
    /// Welt-xz-Ausdehnung der Instanzpositionen.
    pub lo: Vec2,
    pub hi: Vec2,
}

/// Ergebnis eines [`FoliageField::update_cells`].
#[derive(Debug, Default, PartialEq)]
pub struct CellUpdate {
    pub added: Vec<(i32, i32)>,
    pub removed: Vec<(i32, i32)>,
    /// Instanzpuffer wurde neu gepackt (alles neu hochladen).
    pub repacked: bool,
    /// Noch fehlende Zellen im Umkreis (Budget erschöpft).
    pub pending: usize,
}

/// Freiliste über Instanz-Slots (first fit, benachbarte freie Bereiche werden verschmolzen).
#[derive(Debug, Default)]
pub struct SlotAllocator {
    pub capacity: u32,
    free: Vec<(u32, u32)>,
}

impl SlotAllocator {
    pub fn new(capacity: u32) -> Self {
        Self { capacity, free: if capacity > 0 { vec![(0, capacity)] } else { Vec::new() } }
    }

    pub fn alloc(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        let i = self.free.iter().position(|&(_, len)| len >= n)?;
        let (start, len) = self.free[i];
        if len == n {
            self.free.remove(i);
        } else {
            self.free[i] = (start + n, len - n);
        }
        Some(start)
    }

    pub fn release(&mut self, start: u32, n: u32) {
        if n == 0 {
            return;
        }
        let i = self.free.partition_point(|&(s, _)| s < start);
        self.free.insert(i, (start, n));
        // mit Nachfolger, dann Vorgänger verschmelzen
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 {
            self.free[i].1 += self.free[i + 1].1;
            self.free.remove(i + 1);
        }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 {
            self.free[i - 1].1 += self.free[i].1;
            self.free.remove(i);
        }
    }

    pub fn free_slots(&self) -> u32 {
        self.free.iter().map(|f| f.1).sum()
    }
}

/// Ein Draw der Foliage: Mesh-Bereich + Bereich in der Sichtbarkeitsliste.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageDraw {
    pub mesh: MeshId,
    /// Material (Pipeline-Wahl: Billboard oder Mesh).
    pub material: u32,
    pub first: u32,
    pub count: u32,
}

/// Eintrag der Teil-Tabelle (GPU-Layout `struct FoliagePartGpu`, 32 Byte): Material + Überblendbereiche.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FoliagePartGpu {
    pub material: u32,
    pub _pad: [u32; 3],
    /// Einblenden ab/bis, Ausblenden ab/bis (xz-Distanz, m; Sichtweiten-Faktor eingerechnet).
    pub fade: [f32; 4],
}

/// Generierte Foliage einer Map + Zellen.
pub struct FoliageField {
    pub desc: FoliageDesc,
    pub cells: HashMap<(i32, i32), Cell>,
    pub alloc: SlotAllocator,
    /// Zellen, die in der letzten Aktualisierung fehlten (für die Statusanzeige).
    pub pending: usize,
    /// Zeitbudget für das Erzeugen pro Aufruf (ms).
    pub budget_ms: f32,
}

impl FoliageField {
    pub fn new(desc: FoliageDesc) -> Self {
        Self { desc, cells: HashMap::new(), alloc: SlotAllocator::new(0), pending: 0, budget_ms: 4.0 }
    }

    pub fn instance_count(&self) -> usize {
        self.cells.values().map(|c| c.instances.len()).sum()
    }

    /// Umkreis (m) für einen Sichtweiten-Faktor.
    pub fn radius(&self, factor: f32) -> f32 {
        self.desc.max_view_distance() * factor
    }

    /// Lokale Kamera-xz (Terrain-Raum, nur Translation/Skalierung).
    fn local_xz(terrain: &TerrainData, cam: Vec3) -> Vec2 {
        let l = terrain.model.inverse().transform_point3(cam);
        Vec2::new(l.x, l.z)
    }

    fn cell_dist(&self, c: (i32, i32), p: Vec2) -> f32 {
        let cs = self.desc.cell_size;
        let lo = Vec2::new(c.0 as f32, c.1 as f32) * cs;
        p.clamp(lo, lo + Vec2::splat(cs)).distance(p)
    }

    /// Zellen im Umkreis erzeugen (nächste zuerst, bis `budget_ms`), entfernte verwerfen (mit einer Zelle
    /// Hysterese). Neue Instanzen bekommen Slots aus dem Allocator; reicht die Kapazität nicht, wird alles neu
    /// gepackt (`repacked`) und der Puffer muss mit der neuen `alloc.capacity` neu hochgeladen werden.
    pub fn update_cells(&mut self, terrain: &TerrainData, cam: Vec3, factor: f32) -> CellUpdate {
        let mut up = CellUpdate::default();
        let p = Self::local_xz(terrain, cam);
        let r = self.radius(factor);
        let cs = self.desc.cell_size;
        // verwerfen
        let far: Vec<(i32, i32)> = self.cells.keys().copied().filter(|&c| self.cell_dist(c, p) > r + cs).collect();
        for c in far {
            if let Some(cell) = self.cells.remove(&c) {
                self.alloc.release(cell.offset, cell.instances.len() as u32);
                up.removed.push(c);
            }
        }
        if r <= 0.0 {
            self.pending = 0;
            return up;
        }
        // fehlende Zellen im Umkreis, nächste zuerst
        let (c0x, c0z) = (((p.x - r) / cs).floor() as i32, ((p.y - r) / cs).floor() as i32);
        let (c1x, c1z) = (((p.x + r) / cs).floor() as i32, ((p.y + r) / cs).floor() as i32);
        let mut missing: Vec<(f32, (i32, i32))> = Vec::new();
        for cz in c0z..=c1z {
            for cx in c0x..=c1x {
                let d = self.cell_dist((cx, cz), p);
                if d <= r && !self.cells.contains_key(&(cx, cz)) {
                    missing.push((d, (cx, cz)));
                }
            }
        }
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        let t = std::time::Instant::now();
        let mut n_done = 0;
        for &(_, c) in &missing {
            if n_done > 0 && t.elapsed().as_secs_f32() * 1e3 > self.budget_ms {
                break;
            }
            let mut inst = Vec::new();
            self.desc.generate_cell(terrain, c, &mut inst);
            let n = inst.len() as u32;
            let offset = match self.alloc.alloc(n) {
                Some(o) => o,
                None => {
                    self.repack(n);
                    up.repacked = true;
                    self.alloc.alloc(n).expect("nach dem Umpacken ist Platz")
                }
            };
            let (min_y, max_y) = inst.iter().fold((f32::MAX, f32::MIN), |(a, b), i| (a.min(i.pos[1]), b.max(i.pos[1] + i.height * 4.0)));
            let (lo, hi) = inst.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(a, b), i| {
                let q = Vec2::new(i.pos[0], i.pos[2]);
                (a.min(q), b.max(q))
            });
            let mut groups: Vec<u32> = inst.iter().map(|i| i.group).collect();
            groups.sort_unstable();
            groups.dedup();
            self.cells.insert(c, Cell { instances: inst, groups, offset, min_y, max_y, lo, hi });
            up.added.push(c);
            n_done += 1;
        }
        up.pending = missing.len() - n_done;
        self.pending = up.pending;
        up
    }

    /// Texturbedarf der erzeugten Foliage eintragen (siehe [`crate::texture_demand`]).
    pub fn texture_need(&self, view: &crate::texture_demand::DemandView, factor: f32, meshes: &[crate::geometry::MeshRange], need: &mut [f32]) {
        let mut nearest = vec![f32::INFINITY; self.desc.groups.len()];
        for c in self.cells.values().filter(|c| !c.instances.is_empty()) {
            let (lo, hi) = (Vec3::new(c.lo.x, c.min_y, c.lo.y), Vec3::new(c.hi.x, c.max_y, c.hi.y));
            let d = view.eye.clamp(lo, hi).distance(view.eye);
            for &g in &c.groups {
                if let Some(n) = nearest.get_mut(g as usize) {
                    *n = n.min(d);
                }
            }
        }
        for (g, &d) in self.desc.groups.iter().zip(&nearest).filter(|(_, d)| d.is_finite()) {
            let mut start = 0.0f32;
            for lod in &g.lods {
                let end = lod.view_distance * factor;
                if d < end {
                    for p in &lod.parts {
                        let density = meshes.get(p.mesh.0 as usize).map_or(0.0, |m| m.uv_density);
                        if let Some(n) = need.get_mut(p.material as usize) {
                            *n = n.max(view.texels(d.max(start), if density > 1e-6 { density } else { 1.0 }));
                        }
                    }
                }
                start = (lod.view_distance - lod.blend_out) * factor;
            }
        }
    }

    /// Verwirft alle erzeugten Zellen, die das lokale Rechteck `lo..hi` (m) berühren (werden beim nächsten
    /// [`Self::update_cells`] neu erzeugt). Rückgabe: Anzahl verworfener Zellen.
    pub fn invalidate_rect(&mut self, lo: Vec2, hi: Vec2) -> usize {
        let cs = self.desc.cell_size;
        let hit: Vec<(i32, i32)> = self
            .cells
            .keys()
            .copied()
            .filter(|&(cx, cz)| {
                let (a, b) = (Vec2::new(cx as f32, cz as f32) * cs, Vec2::new(cx as f32 + 1.0, cz as f32 + 1.0) * cs);
                a.x <= hi.x + cs && b.x >= lo.x - cs && a.y <= hi.y + cs && b.y >= lo.y - cs
            })
            .collect();
        for c in &hit {
            if let Some(cell) = self.cells.remove(c) {
                self.alloc.release(cell.offset, cell.instances.len() as u32);
            }
        }
        hit.len()
    }

    /// Überschreibt ein Texel-Rechteck (`x, y, w, h`) der Density Map mit Quelle `source` und verwirft die
    /// betroffenen Zellen. `value(x, y)` liefert den neuen Pixelwert. `false`, wenn keine Layer passt.
    pub fn update_density(&mut self, source: &std::path::Path, rect: [usize; 4], value: &dyn Fn(usize, usize) -> u16) -> bool {
        let size_m = self.desc.terrain_size;
        let Some(layer) = self.desc.layers.iter_mut().find(|l| l.source.as_deref().is_some_and(|s| same_path(s, source))) else {
            return false;
        };
        let n = layer.density.size as usize;
        let data = Arc::make_mut(&mut layer.density.data);
        let [x0, y0, w, h] = rect;
        for y in y0..(y0 + h).min(n) {
            for x in x0..(x0 + w).min(n) {
                data[y * n + x] = value(x, y);
            }
        }
        let t = size_m / n as f32;
        let lo = Vec2::new(x0 as f32 * t - size_m * 0.5, y0 as f32 * t - size_m * 0.5);
        let hi = lo + Vec2::new(w as f32 * t, h as f32 * t);
        self.invalidate_rect(lo, hi);
        true
    }

    /// Alle Zellen dicht packen, Kapazität für `extra` weitere Instanzen (verdoppelnd) schaffen.
    fn repack(&mut self, extra: u32) {
        let used: u32 = self.cells.values().map(|c| c.instances.len() as u32).sum();
        let cap = (used + extra).max(self.alloc.capacity * 2).max(1 << 16).next_power_of_two();
        let mut next = 0;
        let mut keys: Vec<(i32, i32)> = self.cells.keys().copied().collect();
        keys.sort_unstable();
        for k in keys {
            let c = self.cells.get_mut(&k).expect("Zelle");
            c.offset = next;
            next += c.instances.len() as u32;
        }
        self.alloc = SlotAllocator::new(cap);
        let _ = self.alloc.alloc(next);
    }

    /// Sichtbarkeitsliste: je Teil (Gruppe × LOD × Subset) die Instanz-Slots, die in dessen Distanzbereich liegen
    /// (inkl. Ausblendbereich). `ready(material)`: Material darstellbar (z. B. Maske geladen).
    /// Füllt `entries` ([Slot, Teil-Index]) und `draws`; `parts` = Teil-Tabelle für den Shader.
    #[allow(clippy::too_many_arguments)]
    pub fn build_visible(
        &self,
        frustum: &Frustum,
        cam: Vec3,
        factor: f32,
        ready: &dyn Fn(u32) -> bool,
        entries: &mut Vec<[u32; 2]>,
        draws: &mut Vec<FoliageDraw>,
        parts: &mut Vec<FoliagePartGpu>,
    ) {
        entries.clear();
        draws.clear();
        parts.clear();
        // Teil-Tabelle: (Gruppe, LOD) → erster Teil; Buckets je (Gruppe, LOD)
        let groups = &self.desc.groups;
        let mut lod_base = Vec::with_capacity(groups.len());
        let mut part_meta: Vec<(MeshId, u32)> = Vec::new();
        for g in groups {
            lod_base.push(parts.len() as u32);
            for (l, lod) in g.lods.iter().enumerate() {
                let (fi0, fi1) = if l == 0 { (-2.0, -1.0) } else { let p = &g.lods[l - 1]; ((p.view_distance - p.blend_out) * factor, p.view_distance * factor) };
                let (fo0, fo1) = ((lod.view_distance - lod.blend_out) * factor, lod.view_distance * factor);
                // Platzhalter, damit jeder (Gruppe, LOD) genau `parts.len()` Teile hat
                for part in &lod.parts {
                    parts.push(FoliagePartGpu { material: part.material, _pad: [0; 3], fade: [fi0, fi1.max(fi0 + 1e-3), fo0, fo1.max(fo0 + 1e-3)] });
                    part_meta.push((part.mesh, part.material));
                }
            }
        }
        if parts.is_empty() {
            return;
        }
        // (Gruppe, LOD) → Bucket mit Slots
        let mut bucket_index: Vec<Vec<u32>> = groups.iter().map(|g| vec![u32::MAX; g.lods.len()]).collect();
        let mut buckets: Vec<Vec<u32>> = Vec::new();
        let cam2 = Vec2::new(cam.x, cam.z);
        let r = self.radius(factor);
        let cs = self.desc.cell_size;
        for cell in self.cells.values() {
            if cell.instances.is_empty() {
                continue;
            }
            // Zell-AABB (Welt-xz der Instanzen + Rand für die Shape-Ausdehnung)
            let (lo, hi) = (cell.lo - Vec2::splat(2.0), cell.hi + Vec2::splat(2.0));
            if cam2.clamp(lo, hi).distance(cam2) > r + cs {
                continue;
            }
            if !frustum.intersects_aabb(Vec3::new(lo.x, cell.min_y - 1.0, lo.y), Vec3::new(hi.x, cell.max_y, hi.y)) {
                continue;
            }
            for (k, inst) in cell.instances.iter().enumerate() {
                let Some(g) = groups.get(inst.group as usize) else { continue };
                let d = Vec2::new(inst.pos[0], inst.pos[2]).distance(cam2);
                for (l, lod) in g.lods.iter().enumerate() {
                    let start = if l == 0 { 0.0 } else { (g.lods[l - 1].view_distance - g.lods[l - 1].blend_out) * factor };
                    if d < start || d >= lod.view_distance * factor || lod.parts.is_empty() {
                        continue;
                    }
                    let b = &mut bucket_index[inst.group as usize][l];
                    if *b == u32::MAX {
                        *b = buckets.len() as u32;
                        buckets.push(Vec::new());
                    }
                    buckets[*b as usize].push(cell.offset + k as u32);
                }
            }
        }
        for (gi, g) in groups.iter().enumerate() {
            let mut part = lod_base[gi];
            for (l, lod) in g.lods.iter().enumerate() {
                let b = bucket_index[gi][l];
                for _ in &lod.parts {
                    let (mesh, material) = part_meta[part as usize];
                    if b != u32::MAX && ready(material) {
                        let slots = &buckets[b as usize];
                        let first = entries.len() as u32;
                        entries.extend(slots.iter().map(|&s| [s, part]));
                        draws.push(FoliageDraw { mesh, material, first, count: slots.len() as u32 });
                    }
                    part += 1;
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use glam::Mat4;

    /// Flaches Terrain 257² (256 m, Höhe 0..), Density Map 512² (0,5 m) mit einem Wert überall.
    pub fn flat_terrain(slope: bool) -> TerrainData {
        let n = 257u32;
        let heights = (0..n * n).map(|i| if slope { ((i % n) * 100) as u16 } else { 1000 }).collect();
        TerrainData::new(n, n, heights, 255.0, 1.0, Mat4::IDENTITY)
    }

    pub fn desc(value: u16, spacing: f32, hpv: f32) -> FoliageDesc {
        let size = 512;
        let density = DensityMap { size, data: Arc::new(vec![value; (size * size) as usize]), type_bits: 2 };
        let st = |shapes: Vec<(f32, u32)>| FoliageStateDesc {
            spacing: [spacing, spacing],
            width: 1.0,
            height: 1.0,
            width_variance: 0.2,
            height_variance: 0.4,
            horizontal_position_variance: hpv,
            shapes,
        };
        let t = FoliageTypeDesc {
            name: "grass".into(),
            sublayers: vec![FoliageSubLayer { channel_offset: 0, num_channels: 4, states: vec![None, Some(st(vec![(3.0, 0), (1.0, 1)]))] }],
        };
        let lod = |vd| FoliageLodDesc { view_distance: vd, blend_out: 2.0, parts: vec![FoliagePart { mesh: MeshId(0), material: 1 }] };
        FoliageDesc {
            terrain_size: 256.0,
            cell_size: 16.0,
            layers: vec![FoliageMapLayer { density, source: None, types: vec![Some(t), None, None] }],
            groups: vec![FoliageGroup { lods: vec![lod(18.0), lod(80.0)] }, FoliageGroup { lods: vec![lod(18.0), lod(80.0)] }],
        }
    }

    /// Pixelwert: Typ 1 (2 Bit), Zustand 2.
    pub const GRASS: u16 = 1 | (2 << 2);

    #[test]
    fn same_cell_gives_same_instances_and_density_matches() {
        let t = flat_terrain(false);
        let d = desc(GRASS, 0.5, 0.5);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        d.generate_cell(&t, (1, -2), &mut a);
        d.generate_cell(&t, (1, -2), &mut b);
        assert_eq!(a, b, "deterministisch");
        // Dichte: 1/0,5² = 4 Blöcke/m² → 16² · 4 = 1024 je Zelle
        assert_eq!(a.len(), 1024);
        // alle in der Zelle (Basisraster), Jitter höchstens ±hpv·Abstand
        for i in &a {
            assert!(i.pos[0] >= 16.0 - 0.25 - 1e-3 && i.pos[0] < 32.0 + 0.25, "{:?}", i.pos);
            assert!(i.pos[2] >= -32.0 - 0.25 - 1e-3 && i.pos[2] < -16.0 + 0.25);
            assert!(i.width >= 0.9 - 1e-6 && i.width <= 1.1 + 1e-6);
            assert!(i.height >= 0.8 - 1e-6 && i.height <= 1.2 + 1e-6);
        }
        // Variantengewichte 3:1
        let g1 = a.iter().filter(|i| i.group == 1).count() as f32 / a.len() as f32;
        assert!((g1 - 0.25).abs() < 0.05, "Anteil Variante 2: {g1}");
        // Zellen überlappen nicht und lassen keine Lücke: 2×2 Zellen = 4× so viele, alle verschieden
        let mut all = Vec::new();
        for c in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            d.generate_cell(&t, c, &mut all);
        }
        assert_eq!(all.len(), 4096);
        let mut keys: Vec<(i64, i64)> = all.iter().map(|i| ((i.pos[0] * 1000.0) as i64, (i.pos[2] * 1000.0) as i64)).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 4096);
    }

    #[test]
    fn density_update_regenerates_only_touched_cells() {
        let t = flat_terrain(false);
        let mut d = desc(GRASS, 0.5, 0.5);
        d.layers[0].source = Some("C:/Map/Data/densityMap_fruits.gdm".into());
        let mut f = FoliageField::new(d);
        f.budget_ms = 1e6;
        let cam = Vec3::new(8.0, 0.0, 8.0);
        f.update_cells(&t, cam, 0.25);
        let before = f.cells.len();
        assert!(before > 4);
        let total = f.instance_count();
        // 8 × 8 m (16 × 16 Texel) bei lokal 0..8 m leeren → genau die Zelle (0, 0) ist leer
        let hit = f.update_density(std::path::Path::new("c:\\map\\data\\densitymap_fruits.gdm"), [256, 256, 16, 16], &|_, _| 0);
        assert!(hit, "Pfad ohne Groß-/Kleinschreibung erkannt");
        assert!(f.cells.len() < before, "betroffene Zellen verworfen");
        let up = f.update_cells(&t, cam, 0.25);
        assert!(!up.added.is_empty());
        // 4 Blöcke/m² auf 64 m² entfernt; am Rand tasten gejitterte Blöcke Nachbartexel ab
        let removed = total - f.instance_count();
        assert!(removed.abs_diff(8 * 8 * 4) <= 16, "{removed}");
        assert!(!f.update_density(std::path::Path::new("other.gdm"), [0, 0, 1, 1], &|_, _| 0));
    }

    #[test]
    fn empty_and_unknown_values_produce_nothing() {
        let t = flat_terrain(false);
        for v in [0, 1 /* Zustand 0 */, 1 | (1 << 2) /* Zustand ohne Shapes */, 2 | (2 << 2) /* Typ ohne XML */, 1 | (9 << 2)] {
            let mut out = Vec::new();
            desc(v, 0.5, 0.5).generate_cell(&t, (0, 0), &mut out);
            assert!(out.is_empty(), "Value {v}");
        }
    }

    #[test]
    fn instances_sit_on_rendered_terrain() {
        let t = flat_terrain(true);
        let d = desc(GRASS, 0.7, 0.5);
        let mut out = Vec::new();
        d.generate_cell(&t, (-3, 2), &mut out);
        assert!(!out.is_empty());
        for i in &out {
            let h = t.surface_height_local(i.pos[0], i.pos[2], 1).unwrap();
            assert!((i.pos[1] - h).abs() < 1e-3, "{} vs {h}", i.pos[1]);
        }
        // Terrain verschoben: Foliage zieht mit
        let mut moved = t.clone();
        moved.model = Mat4::from_translation(Vec3::new(10.0, 5.0, 0.0));
        let mut out2 = Vec::new();
        d.generate_cell(&moved, (-3, 2), &mut out2);
        assert_eq!(out2.len(), out.len());
        assert!((out2[0].pos[0] - out[0].pos[0] - 10.0).abs() < 1e-4 && (out2[0].pos[1] - out[0].pos[1] - 5.0).abs() < 1e-4);
    }

    #[test]
    fn density_follows_density_map_texels() {
        // Halbe Map belegt (x < 0): Instanzen nur dort
        let t = flat_terrain(false);
        let mut d = desc(GRASS, 0.5, 0.5);
        let n = d.layers[0].density.size;
        let data: Vec<u16> = (0..n * n).map(|i| if i % n < n / 2 { GRASS } else { 0 }).collect();
        d.layers[0].density.data = Arc::new(data);
        let mut out = Vec::new();
        d.generate_cell(&t, (-1, 0), &mut out);
        d.generate_cell(&t, (0, 0), &mut out);
        assert!(out.iter().all(|i| i.pos[0] < 0.0));
        // Sollwert: 16 m × 16 m × 4/m²; an der Kante entscheidet die gejitterte Position
        assert!((out.len() as i32 - 1024).abs() < 60, "{}", out.len());
    }

    #[test]
    fn slot_allocator_reuses_and_merges() {
        let mut a = SlotAllocator::new(100);
        let x = a.alloc(30).unwrap();
        let y = a.alloc(30).unwrap();
        let z = a.alloc(30).unwrap();
        assert_eq!((x, y, z), (0, 30, 60));
        assert_eq!(a.alloc(20), None);
        a.release(y, 30);
        assert_eq!(a.alloc(10), Some(30));
        a.release(30, 10);
        a.release(x, 30);
        a.release(z, 30);
        assert_eq!(a.free_slots(), 100);
        assert_eq!(a.alloc(100), Some(0), "alles wieder zusammenhängend");
    }

    fn frustum_looking(cam: Vec3, dir: Vec3) -> Frustum {
        let view = Mat4::look_to_rh(cam, dir, Vec3::Y);
        Frustum::from_view_proj(crate::math::perspective_reverse_z(70f32.to_radians(), 1.5, 0.1) * view)
    }

    #[test]
    fn cells_update_incrementally_when_camera_moves() {
        let t = flat_terrain(false);
        let mut f = FoliageField::new(desc(GRASS, 0.5, 0.5));
        f.budget_ms = 1e9;
        let cam = Vec3::new(0.0, 10.0, 0.0);
        let up = f.update_cells(&t, cam, 0.25); // Radius 20 m
        assert!(up.added.len() > 4 && up.removed.is_empty() && up.pending == 0);
        let first = f.cells.len();
        // gleiche Kamera: nichts zu tun
        let up = f.update_cells(&t, cam, 0.25);
        assert!(up.added.is_empty() && up.removed.is_empty());
        // 16 m weiter: nur eine Reihe neu, keine Neuerzeugung bestehender Zellen
        let before: HashMap<(i32, i32), u32> = f.cells.iter().map(|(k, c)| (*k, c.offset)).collect();
        let up = f.update_cells(&t, cam + Vec3::new(16.0, 0.0, 0.0), 0.25);
        assert!(!up.added.is_empty() && up.added.len() < first, "{} von {first}", up.added.len());
        for (k, c) in &f.cells {
            if let Some(o) = before.get(k) {
                if !up.repacked {
                    assert_eq!(*o, c.offset, "bestehende Zelle unverändert");
                }
            }
        }
        // weit weg: alte Zellen verworfen, Slots wiederverwendet
        let up = f.update_cells(&t, cam + Vec3::new(100.0, 0.0, 100.0), 0.25);
        assert!(!up.removed.is_empty());
        assert!(f.cells.keys().all(|&c| f.cell_dist(c, Vec2::new(100.0, 100.0)) <= 20.0 + 16.0));
        // Budget 0: höchstens eine Zelle pro Aufruf, Rest bleibt offen
        let mut g = FoliageField::new(desc(GRASS, 0.5, 0.5));
        g.budget_ms = 0.0;
        let up = g.update_cells(&t, cam, 0.25);
        assert_eq!(up.added.len(), 1);
        assert!(up.pending > 0);
        // Slots überlappen nie
        let mut ranges: Vec<(u32, u32)> = f.cells.values().map(|c| (c.offset, c.offset + c.instances.len() as u32)).collect();
        ranges.sort_unstable();
        assert!(ranges.windows(2).all(|w| w[0].1 <= w[1].0));
        assert!(ranges.last().unwrap().1 <= f.alloc.capacity);
    }

    /// Laufzeit: Erzeugen aller Zellen im 80-m-Umkreis bei Wiesendichte (2,7 Blöcke/m) und eine Sichtbarkeitsliste.
    /// `cargo test -p render --release foliage_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn foliage_timing() {
        let t = flat_terrain(false);
        let mut f = FoliageField::new(desc(GRASS, 1.0 / 2.7, 0.3));
        f.budget_ms = 1e9;
        let cam = Vec3::new(0.0, 2.0, 0.0);
        let s = std::time::Instant::now();
        f.update_cells(&t, cam, 1.0);
        let gen = s.elapsed().as_secs_f64() * 1e3;
        let fr = frustum_looking(cam, Vec3::new(0.0, -0.2, -1.0));
        let (mut e, mut d, mut p) = (Vec::new(), Vec::new(), Vec::new());
        let s = std::time::Instant::now();
        for _ in 0..10 {
            f.build_visible(&fr, cam, 1.0, &|_| true, &mut e, &mut d, &mut p);
        }
        let vis = s.elapsed().as_secs_f64() * 1e2;
        eprintln!("{} Zellen, {} Instanzen: Erzeugen {gen:.1} ms ({:.3} ms/Zelle), Sichtbarkeit {vis:.2} ms, {} Einträge", f.cells.len(), f.instance_count(), gen / f.cells.len() as f64, e.len());
    }

    #[test]
    fn visible_list_picks_lods_by_distance() {
        let t = flat_terrain(false);
        let mut f = FoliageField::new(desc(GRASS, 0.5, 0.5));
        f.budget_ms = 1e9;
        let cam = Vec3::new(0.0, 2.0, 0.0);
        f.update_cells(&t, cam, 1.0);
        let fr = frustum_looking(cam, Vec3::new(0.0, -0.2, -1.0));
        let (mut e, mut d, mut p) = (Vec::new(), Vec::new(), Vec::new());
        f.build_visible(&fr, cam, 1.0, &|_| true, &mut e, &mut d, &mut p);
        assert_eq!(p.len(), 4, "2 Gruppen × 2 LODs × 1 Teil");
        assert_eq!(p[1].fade, [16.0, 18.0, 78.0, 80.0]);
        let slot_pos = |s: u32| {
            let c = f.cells.values().find(|c| s >= c.offset && s < c.offset + c.instances.len() as u32).unwrap();
            let i = &c.instances[(s - c.offset) as usize];
            Vec2::new(i.pos[0], i.pos[2]).distance(Vec2::new(cam.x, cam.z))
        };
        let mut lod0 = 0;
        let mut both = 0;
        for dr in &d {
            for en in &e[dr.first as usize..(dr.first + dr.count) as usize] {
                let dist = slot_pos(en[0]);
                let lod = en[1] % 2;
                if lod == 0 {
                    lod0 += 1;
                    assert!(dist < 18.0);
                } else {
                    assert!((16.0..80.0).contains(&dist));
                    if dist < 18.0 {
                        both += 1;
                    }
                }
            }
        }
        assert!(lod0 > 100 && both > 10, "LOD0 {lod0}, Überblendbereich {both}");
        // nicht bereite Materialien werden nicht gezeichnet; Faktor verkleinert den Bereich
        f.build_visible(&fr, cam, 1.0, &|_| false, &mut e, &mut d, &mut p);
        assert!(d.is_empty() && e.is_empty());
        f.build_visible(&fr, cam, 0.5, &|_| true, &mut e, &mut d, &mut p);
        assert_eq!(p[1].fade, [8.0, 9.0, 39.0, 40.0]);
        assert!(e.iter().all(|en| slot_pos(en[0]) < 40.0));
    }
}
