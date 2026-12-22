//! terrainDecal-Meshes: Projektion aufs Terrain (Geometrie für [`render::decal`]) und Messungen relativ zum
//! Terrain (Tests).
//!
//! GIANTS projiziert `terrainDecal="true"`-Shapes aufs Terrain [GE, Nutzer]. In mapUS liegen die Decal-Meshes
//! selbst bis zu 7,6 m über/unter dem Terrain (41 % der Fläche > 1 cm darunter) – als normale Meshes gezeichnet
//! „buggen“ sie deshalb in den Boden. Siehe `docs/format/i3d-scene.md`.

use std::collections::HashMap;
use std::sync::Arc;

use render::decal::{drape_sampled, DecalSource};
#[cfg(test)]
use render::decal::vertex_height;
use render::glam::Mat4;
use render::glam::Vec3;
use render::{TerrainData, TerrainDecal};
use scene::MapDocument;

use crate::references::RefLibrary;
use crate::render_sync::RenderSync;

/// CPU-Geometrie eines terrainDecal-Shapes (alle Subsets).
#[derive(Clone, Debug, Default)]
pub struct DecalMesh {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    /// Indizes (bereits um `base_vertex` korrigiert), Subset i = `parts[i]` (erster Index, Anzahl).
    pub indices: Vec<u32>,
    pub parts: Vec<(u32, u32)>,
}

impl DecalMesh {
    pub fn from_mesh(m: &shapes::Mesh) -> DecalMesh {
        let mut idx = m.indices_u32().into_owned();
        let n = m.positions.len() as u32;
        let mut parts = Vec::new();
        if m.subsets.is_empty() {
            parts.push((0, idx.len() as u32));
        }
        for s in &m.subsets {
            let (a, b) = (s.first_index as usize, (s.first_index + s.num_indices) as usize);
            let Some(slice) = idx.get(a..b) else {
                parts.push((0, 0));
                continue;
            };
            // wie render_sync::build_geometry: absolut, sonst relativ zu firstVertex
            let (lo, hi) = slice.iter().fold((u32::MAX, 0), |(x, y), &i| (x.min(i), y.max(i)));
            let in_abs = !slice.is_empty() && lo >= s.first_vertex && hi < s.first_vertex + s.num_vertices;
            let base = if in_abs || s.first_vertex == 0 || slice.is_empty() || hi + s.first_vertex >= n { 0 } else { s.first_vertex };
            for i in &mut idx[a..b] {
                *i += base;
            }
            parts.push((s.first_index, s.num_indices));
        }
        DecalMesh { positions: m.positions.clone(), uvs: m.uvs[0].clone(), tangents: m.tangents.clone(), colors: m.colors.clone(), indices: idx, parts }
    }

    /// Projiziert Subset `subset` mit Weltmatrix `world` aufs Terrain.
    /// Rückgabe: mittlere Höhe der Mesh-Vertices über dem Terrain (siehe [`render::decal::drape`]).
    pub fn drape(&self, t: &TerrainData, world: Mat4, subset: u32, out: &mut Vec<render::DecalVertex>, samples: &mut Vec<Vec3>) -> f32 {
        let Some(&(first, count)) = self.parts.get(subset as usize) else { return 0.0 };
        let Some(indices) = self.indices.get(first as usize..(first + count) as usize) else { return 0.0 };
        let src = DecalSource {
            positions: &self.positions,
            uvs: self.uvs.as_deref(),
            tangents: self.tangents.as_deref(),
            colors: self.colors.as_deref(),
            indices,
        };
        drape_sampled(t, world, &src, out, samples)
    }
}

/// Ergänzt `out` um die CPU-Geometrie der angegebenen Shapes eines Dokuments.
pub fn add_decal_meshes(doc: &MapDocument, out: &mut HashMap<u32, Arc<DecalMesh>>, shape_ids: impl IntoIterator<Item = u32>) {
    for id in shape_ids {
        if let std::collections::hash_map::Entry::Vacant(entry) = out.entry(id) {
            if let Some(mesh) = doc.shape_entity(id).and_then(|e| e.as_mesh()) {
                entry.insert(Arc::new(DecalMesh::from_mesh(mesh)));
            }
        }
    }
}

/// Bewegte oder neu geladene Projektionen, die noch neu aufs Terrain gelegt werden müssen. Beim Verschieben sehr
/// vieler Decals verteilt sich das reihum über mehrere Bilder, statt die Oberfläche anzuhalten.
#[derive(Default)]
pub struct DecalQueue {
    slots: std::collections::VecDeque<usize>,
    queued: std::collections::HashSet<usize>,
}

impl DecalQueue {
    /// Zeit pro Bild fürs Projizieren.
    const BUDGET: std::time::Duration = std::time::Duration::from_micros(1500);
    const BATCH: usize = 32;

    pub fn push(&mut self, slots: impl IntoIterator<Item = usize>) {
        self.slots.extend(slots.into_iter().filter(|s| self.queued.insert(*s)));
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.queued.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Die nächsten Projektionen (mindestens eine Portion). `None`, wenn eine nicht gebaut werden konnte und deshalb
    /// alle neu nötig sind.
    pub fn build(&mut self, map: &MapDocument, sync: &mut RenderSync, refs: Option<&RefLibrary>, terrain: &TerrainData) -> Option<Vec<TerrainDecal>> {
        let start = std::time::Instant::now();
        let mut out = Vec::new();
        while !self.slots.is_empty() && (out.is_empty() || start.elapsed() < Self::BUDGET) {
            let batch: Vec<usize> = self.slots.drain(..self.slots.len().min(Self::BATCH)).collect();
            for s in &batch {
                self.queued.remove(s);
            }
            // Inzwischen gelöschte Decals zeichnet der Renderer nicht mehr.
            let batch: Vec<usize> = batch.into_iter().filter(|&s| sync.slot_decal[s].is_some()).collect();
            let built = build_slots(map, sync, refs, Some(terrain), batch.iter().copied());
            if built.len() != batch.len() {
                return None;
            }
            out.extend(built);
        }
        Some(out)
    }
}

/// Projektionen aller terrainDecal-Slots (Map + Referenz-Inhalte). Leer ohne Terrain.
pub fn build(map: &MapDocument, sync: &mut RenderSync, refs: Option<&RefLibrary>, terrain: Option<&TerrainData>) -> Vec<TerrainDecal> {
    let slots: Vec<usize> = sync.slot_decal.iter().enumerate().filter_map(|(s, d)| d.map(|_| s)).collect();
    build_slots(map, sync, refs, terrain, slots.into_iter())
}

fn build_slots(map: &MapDocument, sync: &mut RenderSync, refs: Option<&RefLibrary>, terrain: Option<&TerrainData>,
                   slots: impl Iterator<Item = usize> + Clone) -> Vec<TerrainDecal> {
    let Some(t) = terrain else { return Vec::new() };
    // Geometrie der Map-Shapes einmal aufbereiten; sie bleibt bis zur nächsten Extraktion (Mesh ersetzt) gültig.
    let (slot_ref, slot_shape) = (&sync.slot_ref, &sync.slot_shape);
    let ids = slots.clone().filter(|&s| slot_ref[s].is_none()).map(|s| slot_shape[s]);
    add_decal_meshes(map, &mut sync.decal_meshes, ids);
    let sync = &*sync;
    let mut jobs: Vec<(usize, Arc<DecalMesh>, crate::render_sync::DecalInfo)> = slots
        .filter_map(|s| {
            let d = sync.slot_decal[s]?;
            let mesh = match sync.slot_ref[s] {
                None => sync.decal_meshes.get(&sync.slot_shape[s])?.clone(),
                Some(f) => refs?.decal_mesh(f, sync.slot_shape[s])?.clone(),
            };
            Some((s, mesh, d))
        })
        .collect();
    // Equal layer/height uses list order. Streamed slots can arrive in any order.
    jobs.sort_by_key(|(slot, _, _)| map.scene_position(sync.slot_node[*slot]));
    let drape_job = |(s, mesh, d): &(usize, Arc<DecalMesh>, crate::render_sync::DecalInfo)| {
        let mut vertices = Vec::new();
        let mut samples = Vec::new();
        let height = mesh.drape(t, sync.instances[*s].model, d.subset, &mut vertices, &mut samples);
        TerrainDecal { slot: *s as u32, layer: d.layer, height, vertices, samples }
    };
    use rayon::prelude::*;
    if jobs.len() < 8 { return jobs.iter().map(drape_job).collect(); }
    crate::workers().install(|| jobs.par_iter().map(drape_job).collect())
}

/// Punkte (lokal im Terrain), an denen ein terrainDecal-Node der Map gezeichnet wird: Vertices der Projektion
/// mit der Höhe, die der Vertex-Shader bei Stride 1 (Nahbereich) berechnet.
#[cfg(test)]
pub fn rendered_points(map: &MapDocument, t: &TerrainData, node: scene::NodeId) -> Vec<Vec3> {
    let mut out = Vec::new();
    let Some(inst) = map.render_instance(node) else { return out };
    let Some(mesh) = map.shapes().and_then(|s| s.meshes().find(|m| m.id == inst.shape_id)) else { return out };
    let dm = DecalMesh::from_mesh(mesh);
    let mut v = Vec::new();
    for subset in 0..dm.parts.len() as u32 {
        dm.drape(t, inst.world, subset, &mut v, &mut Vec::new());
    }
    for x in &v {
        let (lx, lz) = t.texel_to_local(x.texel().x, x.texel().y);
        out.push(Vec3::new(lx, vertex_height(t, x, 1), lz));
    }
    out
}

/// Abtastpunkte der Mesh-Geometrie eines Shape-Nodes (lokal im Terrain): Ecken + baryzentrisches Gitter ≤ 0,5 m.
#[cfg(test)]
pub fn mesh_points(map: &MapDocument, t: &TerrainData, node: scene::NodeId) -> Vec<Vec3> {
    let mut out = Vec::new();
    let Some(inst) = map.render_instance(node) else { return out };
    let Some(mesh) = map.shapes().and_then(|s| s.meshes().find(|m| m.id == inst.shape_id)) else { return out };
    let to_local = t.model.inverse() * inst.world;
    let p: Vec<Vec3> = mesh.positions.iter().map(|&v| to_local.transform_point3(Vec3::from(v))).collect();
    for tri in mesh.indices_u32().chunks_exact(3) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| p.get(i as usize).copied());
        let (Some(a), Some(b), Some(c)) = (a, b, c) else { continue };
        let l = a.distance(b).max(b.distance(c)).max(c.distance(a));
        let n = ((l / 0.5).ceil() as u32).clamp(1, 40);
        for i in 0..=n {
            for j in 0..=n - i {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                out.push(a + (b - a) * u + (c - a) * v);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// mapUS: `BETTEREDITOR_MAPUS` oder `<repo>/mapUS.i3d`.
    pub(crate) fn map_us() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("BETTEREDITOR_MAPUS").map(PathBuf::from).filter(|p| p.exists()) {
            return Some(p);
        }
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        p.exists().then_some(p)
    }

    fn stats(name: &str, d: &mut [f32]) {
        if d.is_empty() {
            return;
        }
        d.sort_by(|a, b| a.total_cmp(b));
        let q = |f: f32| d[((d.len() - 1) as f32 * f) as usize];
        let below = |e: f32| d.iter().filter(|&&v| v < -e).count() as f32 / d.len() as f32 * 100.0;
        eprintln!(
            "  {name:28} n={:8}  unter (>1 mm) {:5.1} %  (>1 cm) {:5.1} %  (>5 cm) {:5.1} %  min {:7.3}  p1 {:7.3}  p5 {:7.3}  p50 {:7.3}  p95 {:7.3}",
            d.len(), below(0.001), below(0.01), below(0.05), q(0.0), q(0.01), q(0.05), q(0.5), q(0.95)
        );
    }

    /// Bug (Nutzer): „Terrain-Decals buggen teilweise in den Boden rein.“ GIANTS projiziert terrainDecal-Meshes
    /// aufs Terrain; die Mesh-Geometrie selbst liegt in mapUS bis zu 7,6 m unter/über dem Terrain.
    /// Erwartung: Alles, was wir von einem terrainDecal zeichnen, liegt auf der gerenderten Terrainoberfläche
    /// (Stride 1 = Nahbereich), bis auf f32-Rundung (≤ 5 mm an Steilhängen; Rest deckt der Tiefen-Bias).
    #[test]
    fn map_us_terrain_decals_lie_on_rendered_terrain() {
        let Some(path) = map_us() else { return };
        let map = MapDocument::open(&path).expect("mapUS");
        let t = crate::loader::load_terrain(&map).expect("terrain").expect("terrain");
        let (mut n, mut bad, mut worst) = (0usize, 0usize, 0f32);
        let mut decals = 0;
        for &node in map.nodes() {
            if map.attr(node, "terrainDecal").as_deref() != Some("true") {
                continue;
            }
            decals += 1;
            for p in super::rendered_points(&map, &t, node) {
                let Some(h) = t.surface_height_local(p.x, p.z, 1) else { continue };
                n += 1;
                let d = p.y - h;
                if !(-0.005..=0.005).contains(&d) {
                    bad += 1;
                    worst = worst.max(d.abs());
                }
            }
        }
        eprintln!("{decals} terrainDecal-Nodes, {n} gezeichnete Punkte, {bad} nicht auf dem Terrain (max {worst:.3} m)");
        assert!(decals > 1000 && n > 10_000);
        assert_eq!(bad, 0, "Decal-Punkte neben der Terrainoberfläche (max {worst:.3} m)");
    }

    /// Je terrainDecal-Shape (höchstens `max`): Name, mittlere Farbe (V wie gespeichert, V gespiegelt); gibt
    /// außerdem Vertexfarben und Alpha-Deckung aus.
    fn decal_texture_stats(map: &MapDocument, max: usize) -> Vec<(String, Vec3, Vec3)> {
        use render::assets::{self, LoadOptions};
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for &n in map.nodes() {
            if map.attr(n, "terrainDecal").as_deref() != Some("true") {
                continue;
            }
            let Some(inst) = map.render_instance(n) else { continue };
            let name = map.name(n);
            if !seen.insert(inst.shape_id) || seen.len() > max {
                continue;
            }
            let Some(mesh) = map.shapes().and_then(|s| s.meshes().find(|m| m.id == inst.shape_id)) else { continue };
            let Some(uv) = &mesh.uvs[0] else { continue };
            let Some(m) = inst.material_ids.first().and_then(|&m| map.material(m)) else { continue };
            let Some(p) = m.diffuse_file.and_then(|f| map.file(f)).and_then(|f| assets::resolve_texture_path(&f.path)) else { continue };
            let Ok(t) = assets::load_texture(&p, &LoadOptions { max_size: 512 }) else { continue };
            let Ok(px) = t.decode_level(0) else { continue };
            let (w, h) = (t.width as f32, t.height as f32);
            let sample = |u: f32, v: f32| {
                let x = ((u.rem_euclid(1.0) * w) as usize).min(t.width as usize - 1);
                let y = ((v.rem_euclid(1.0) * h) as usize).min(t.height as usize - 1);
                let o = (y * t.width as usize + x) * 4;
                render::glam::Vec4::new(px[o] as f32, px[o + 1] as f32, px[o + 2] as f32, px[o + 3] as f32) / 255.0
            };
            let mut acc = [render::glam::Vec4::ZERO; 2];
            for tri in mesh.indices_u32().chunks_exact(3) {
                for k in 0..10 {
                    // Punkte im Dreieck (feste baryzentrische Muster)
                    let (a, b) = ((k as f32 * 0.37).fract(), (k as f32 * 0.61).fract());
                    let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
                    let q = |i: usize| render::glam::Vec2::from(uv[tri[i] as usize]);
                    let p = q(0) + (q(1) - q(0)) * a + (q(2) - q(0)) * b;
                    for (j, v) in [p.y, 1.0 - p.y].into_iter().enumerate() {
                        let c = sample(p.x, v);
                        acc[j] += render::glam::Vec4::new(c.x * c.w, c.y * c.w, c.z * c.w, c.w);
                    }
                }
            }
            if let Some(c) = &mesh.colors {
                let (lo, hi) = c.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v[3]), b.max(v[3])));
                let rgb = c.iter().fold(render::glam::Vec3::ZERO, |a, v| a + render::glam::Vec3::new(v[0], v[1], v[2])) / c.len() as f32;
                let mut hist: std::collections::BTreeMap<i32, usize> = Default::default();
                for v in c {
                    *hist.entry((v[3] * 10.0).round() as i32).or_default() += 1;
                }
                let h: Vec<String> = hist.iter().take(8).map(|(k, n)| format!("{:.1}:{n}", *k as f32 / 10.0)).collect();
                eprintln!("{name:28} Vertexfarben: {} Vertices, Alpha {lo:.2}..{hi:.2} [{}], RGB-Mittel {rgb:.2}", c.len(), h.join(" "));
            } else {
                eprintln!("{name:28} keine Vertexfarben; UV-Sets: {}", mesh.uvs.iter().filter(|u| u.is_some()).count());
            }
            let f = |a: render::glam::Vec4| (a.truncate() / a.w.max(1e-6), a.w);
            let (raw, flip) = (f(acc[0]), f(acc[1]));
            let total = acc[0].w.max(acc[1].w).max(1e-6);
            eprintln!(
                "{name:28} wie gespeichert: rgb {:.2} {:.2} {:.2} alpha {:.2} | gespiegelt: rgb {:.2} {:.2} {:.2} alpha {:.2}",
                raw.0.x, raw.0.y, raw.0.z, acc[0].w / total, flip.0.x, flip.0.y, flip.0.z, acc[1].w / total
            );
            out.push((name, raw.0, flip.0));
        }
        out
    }

    /// UV-Konvention der terrainDecals: Mittlere Farbe/Alpha der Diffuse-Textur unter den Dreiecken, mit V wie
    /// gespeichert bzw. gespiegelt (Meshes: v' = 1 − v). `parkingLineYellow` ist nur gespiegelt gelb,
    /// `crossWalkLine` nur gespiegelt weiß; Schmutz-Decals (plasterDirt*) haben nur gespiegelt typische Teil-Deckung.
    #[test]
    fn map_us_terrain_decal_uv_convention() {
        let Some(path) = map_us() else { return };
        let map = MapDocument::open(&path).expect("mapUS");
        let stats = decal_texture_stats(&map, 40);
        let yellow = stats.iter().find(|s| s.0 == "parkingLineYellow").map(|s| (s.1, s.2));
        let (raw, flip) = yellow.expect("parkingLineYellow");
        let yellowness = |c: Vec3| (c.x + c.y) * 0.5 - c.z;
        eprintln!("Gelbanteil: wie gespeichert {:.2}, gespiegelt {:.2}", yellowness(raw), yellowness(flip));
        // gespiegelt (wie Meshes) ist richtig: gelbe Linie gelb; DecalSource rechnet entsprechend um
        assert!(yellowness(flip) > 0.2 && yellowness(raw) < 0.1);
        // terrainDecals in Referenzdateien (Straßen, Laub) – nur Ausgabe
        let base = std::path::Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/mapUS/textures/buildings/infrastructure");
        for f in ["infrastucture.i3d", "decalsInfrastucture.i3d"] {
            if let Ok(doc) = MapDocument::open(base.join(f)) {
                eprintln!("--- {f}");
                decal_texture_stats(&doc, 40);
            }
        }
    }

    /// Messung: Lage der terrainDecal- und bodennahen Meshes relativ zum Terrain (voll aufgelöst bilinear,
    /// gerendert mit Stride 1/2/4/8). Gibt Statistiken aus.
    #[test]
    fn map_us_decal_clearance_probe() {
        let Some(path) = map_us() else { return };
        let map = MapDocument::open(&path).expect("mapUS");
        let t = crate::loader::load_terrain(&map).expect("terrain").expect("terrain");
        let (mut decal, mut ground) = (Vec::new(), Vec::new());
        let mut ground_names: std::collections::HashMap<String, usize> = Default::default();
        let mut per_decal: Vec<String> = Vec::new();
        for &n in map.nodes() {
            let Some(inst) = map.render_instance(n) else { continue };
            if !map.is_visible(n) {
                continue;
            }
            let tmp = mesh_points(&map, &t, n);
            if map.attr(n, "terrainDecal").as_deref() == Some("true") {
                let mut d: Vec<f32> = tmp.iter().filter_map(|p| t.height_at_local(p.x, p.z).map(|h| p.y - h)).collect();
                d.sort_by(|a, b| a.total_cmp(b));
                if !d.is_empty() && per_decal.len() < 4000 {
                    let e = inst.world.to_scale_rotation_translation();
                    per_decal.push(format!("{:28} n={:5} min {:7.3} p50 {:7.3} max {:7.3} scale {:?} rot {:?}", map.name(n), d.len(), d[0], d[d.len()/2], d[d.len()-1], e.0, e.1.to_euler(render::glam::EulerRot::YXZ)));
                }
                decal.extend_from_slice(&tmp);
            } else if !inst.non_renderable && !tmp.is_empty() {
                let near = tmp.iter().filter(|p| t.height_at_local(p.x, p.z).is_some_and(|h| (p.y - h).abs() < 0.3)).count();
                if near as f32 / tmp.len() as f32 > 0.8 {
                    ground.extend_from_slice(&tmp);
                    *ground_names.entry(map.name(n).trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').to_string()).or_default() += 1;
                }
            }
        }
        for l in per_decal.iter().step_by(200) {
            eprintln!("{l}");
        }
        // Beispiel-Positionen (Welt) für Screenshots
        for prefix in ["manhole", "crossWalkLine", "crack", "plasterDirt", "parkingLine", "concreteDecal", "farmGravelLargeDecal", "mudTracksDecal"] {
            if let Some(n) = map.nodes().iter().copied().find(|&n| map.name(n).starts_with(prefix) && map.attr(n, "terrainDecal").as_deref() == Some("true")) {
                eprintln!("{prefix}: {:?}", map.world_matrix(n).map(|m| m.w_axis.truncate()));
            }
        }
        for (lvl, e) in t.level_errors().iter().enumerate().skip(1) {
            let mut e = e.clone();
            e.sort_by(|a, b| a.total_cmp(b));
            let q = |f: f32| e[((e.len() - 1) as f32 * f) as usize];
            eprintln!("LOD-Stufe {lvl} (stride {}): Knotenfehler p50 {:.3} m, p95 {:.3} m, max {:.3} m ({} Knoten)", 1 << lvl, q(0.5), q(0.95), q(1.0), e.len());
        }
        let mut gn: Vec<_> = ground_names.into_iter().collect();
        gn.sort_by(|a, b| b.1.cmp(&a.1));
        eprintln!("bodennahe Nicht-Decal-Meshes (Top 25): {:?}", &gn[..gn.len().min(25)]);
        for (label, pts) in [("terrainDecal", &decal), ("bodennah (kein terrainDecal)", &ground)] {
            eprintln!("{label}: Abstand y − Terrain (m), negativ = unter dem Terrain");
            let mut d: Vec<f32> = pts.iter().filter_map(|p| t.height_at_local(p.x, p.z).map(|h| p.y - h)).collect();
            stats("bilinear (volle Heightmap)", &mut d);
            for s in [1u32, 2, 4, 8, 16] {
                let mut d: Vec<f32> = pts.iter().filter_map(|p| t.surface_height_local(p.x, p.z, s).map(|h| p.y - h)).collect();
                stats(&format!("gerendert stride {s}"), &mut d);
            }
            // andere Diagonale (a–d) bei stride 1
            let mut d: Vec<f32> = pts
                .iter()
                .filter_map(|p| {
                    let px = p.x + 1024.0;
                    let pz = p.z + 1024.0;
                    let (fx, fz) = (px - px.floor(), pz - pz.floor());
                    let (x0, z0) = (p.x.floor(), p.z.floor());
                    let a = t.height_at_local(x0, z0)?;
                    let b = t.height_at_local(x0 + 1.0, z0)?;
                    let c = t.height_at_local(x0, z0 + 1.0)?;
                    let dd = t.height_at_local(x0 + 1.0, z0 + 1.0)?;
                    let h = if fx >= fz { a + (b - a) * fx + (dd - b) * fz } else { a + (c - a) * fz + (dd - c) * fx };
                    Some(p.y - h)
                })
                .collect();
            stats("stride 1, Diagonale a–d", &mut d);
        }
    }
}
