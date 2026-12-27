//! Beispielhaufen für `dynamicFillPlane`, `dynamicFoodPlane` und `fillVolume` (nur Vorschau im Editor).
//!
//! Der Node der XML ist ein geschlossenes Volumen-Mesh (im Basegame `nonRenderable`). Seine Oberseite wird in ein
//! Raster zerlegt; jede Stütze kennt Boden und Deckel des Volumens. Die Oberfläche steigt vom Rand aus mit
//! `maxAllowedHeapAngle` an, höchstens um `maxDelta`, und wird so hoch gelegt, dass der gewünschte Inhalt
//! darunter passt. Hypothese (Spieltest offen): Im Spiel häuft die Engine dort auf, wo abgeladen wird, die genaue
//! Form weicht also ab. `capacity` (Liter) begrenzt den Inhalt bei 100 %.

use std::collections::HashMap;
use std::path::PathBuf;

use glam::{Vec2, Vec3};
use i3dxml::{Document, NodeId};

use crate::MapDocument;

/// Vorgaben ohne Attribut in der XML (Hypothese, wie bei Füllvolumen von Fahrzeugen).
const DEFAULT_ANGLE: f32 = 35.0;
const DEFAULT_DELTA: f32 = 1.0;
/// Rasterweite: Zellen über die schmale Seite, höchstens so viele über die lange.
const CELLS_SHORT: f32 = 24.0;
const CELLS_LONG: f32 = 128.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeapParams {
    /// `maxAllowedHeapAngle` in Grad.
    pub max_angle: f32,
    /// `maxDelta` in Metern: höchste Überhöhung über dem Rand.
    pub max_delta: f32,
    /// `capacity` in Litern.
    pub capacity: Option<f32>,
    /// `allSidePlanes`: Seitenflächen schließen.
    pub sides: bool,
}

impl HeapParams {
    pub fn read(doc: &Document, el: NodeId) -> HeapParams {
        let f = |n: &str| doc.get(el, n).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite());
        HeapParams {
            max_angle: f("maxAllowedHeapAngle").unwrap_or(DEFAULT_ANGLE).clamp(0.0, 85.0),
            max_delta: f("maxDelta").unwrap_or(DEFAULT_DELTA).max(0.0),
            capacity: f("capacity").filter(|&c| c > 0.0),
            sides: doc.get(el, "allSidePlanes").is_none_or(|v| v.trim() != "false"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Column {
    x: f32,
    z: f32,
    floor: f32,
    top: f32,
    /// Überhöhung über dem Rand.
    rise: f32,
    /// Anteilige Grundfläche.
    area: f32,
}

/// Zerlegtes Füllvolumen. Die Zahl der Vertices von [`Self::mesh`] hängt nicht vom Füllgrad ab.
#[derive(Clone, Debug)]
pub struct Heap {
    columns: Vec<Column>,
    triangles: Vec<[u32; 3]>,
    border: Vec<[u32; 2]>,
    /// Inhalt bei 100 % in m³.
    content: f32,
}

/// Dreiecksliste ohne geteilte Vertices.
#[derive(Clone, Debug, Default)]
pub struct HeapMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Lage in Metern (Projektion von oben bzw. entlang der Seite), noch ohne `unitSize`.
    pub uvs: Vec<[f32; 2]>,
}

/// Höhe des Dreiecks über `p`, wenn es dort liegt.
fn height_at(t: &[Vec3; 3], p: Vec2) -> Option<f32> {
    let [a, b, c] = t.map(|v| Vec2::new(v.x, v.z));
    let det = (b - a).perp_dot(c - a);
    if det.abs() < 1e-9 {
        return None;
    }
    let v = (p - a).perp_dot(c - a) / det;
    let w = (b - a).perp_dot(p - a) / det;
    let e = -1e-3;
    (v >= e && w >= e && v + w <= 1.0 - e).then(|| t[0].y + (t[1].y - t[0].y) * v + (t[2].y - t[0].y) * w)
}

/// Teil des Polygons, dessen Koordinate `axis` auf der Seite `sign` von `limit` liegt.
fn clip(poly: &[Vec2], axis: usize, limit: f32, sign: f32) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, &p) in poly.iter().enumerate() {
        let q = poly[(i + 1) % poly.len()];
        let (dp, dq) = ((p[axis] - limit) * sign, (q[axis] - limit) * sign);
        if dp >= 0.0 {
            out.push(p);
        }
        if (dp > 0.0 && dq < 0.0) || (dp < 0.0 && dq > 0.0) {
            let mut s = p.lerp(q, dp / (dp - dq));
            s[axis] = limit;
            out.push(s);
        }
    }
    out
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
    p.distance(a + d * t)
}

/// Kanten, die nur ein Dreieck benutzt, in dessen Umlaufrichtung.
fn open_edges(triangles: &[[u32; 3]]) -> Vec<[u32; 2]> {
    let mut count: HashMap<[u32; 2], u32> = HashMap::new();
    let edges = || triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]);
    for [a, b] in edges() {
        *count.entry([a.min(b), a.max(b)]).or_default() += 1;
    }
    edges().filter(|&[a, b]| count[&[a.min(b), a.max(b)]] == 1).collect()
}

impl Heap {
    /// `None`, wenn das Mesh keine nach oben zeigende Fläche oder keinen Rauminhalt hat.
    pub fn new(mesh: &shapes::Mesh, params: HeapParams) -> Option<Heap> {
        Self::from_triangles(&mesh.positions, &mesh.absolute_indices(), params)
    }

    fn from_triangles(positions: &[[f32; 3]], indices: &[u32], params: HeapParams) -> Option<Heap> {
        let mut tris: Vec<[Vec3; 3]> = indices
            .chunks_exact(3)
            .filter_map(|t| Some([*positions.get(t[0] as usize)?, *positions.get(t[1] as usize)?, *positions.get(t[2] as usize)?].map(Vec3::from)))
            .filter(|t| t.iter().all(|p| p.is_finite()))
            .collect();
        // Nach innen gedrehte Volumen umdrehen
        let origin = tris.first()?[0];
        if tris.iter().map(|[a, b, c]| (*a - origin).dot((*b - origin).cross(*c - origin))).sum::<f32>() < 0.0 {
            tris.iter_mut().for_each(|t| t.swap(1, 2));
        }
        let up = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).y;
        let floors: Vec<[Vec3; 3]> = tris.iter().filter(|t| up(t) < -1e-7).copied().collect();
        let all_tops: Vec<[Vec3; 3]> = tris.iter().filter(|t| up(t) > 1e-7).copied().collect();
        // Nur die oberste Lage: darunter liegende Absätze sind verdeckt
        let tops: Vec<[Vec3; 3]> = all_tops
            .iter()
            .filter(|t| {
                let c = (t[0] + t[1] + t[2]) / 3.0;
                !all_tops.iter().any(|o| height_at(o, Vec2::new(c.x, c.z)).is_some_and(|y| y > c.y + 1e-3))
            })
            .copied()
            .collect();

        let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for p in tops.iter().flatten() {
            let p = Vec2::new(p.x, p.z);
            (lo, hi) = (lo.min(p), hi.max(p));
        }
        let size = hi - lo;
        let cell = (size.min_element() / CELLS_SHORT).max(size.max_element() / CELLS_LONG);
        if !cell.is_finite() || cell < 1e-5 {
            return None;
        }

        let mut columns: Vec<Column> = Vec::new();
        let mut index: HashMap<[i32; 2], u32> = HashMap::new();
        let mut triangles = Vec::new();
        for t in &tops {
            let poly = t.map(|p| Vec2::new(p.x, p.z));
            let (a, b) = (poly[0].min(poly[1]).min(poly[2]), poly[0].max(poly[1]).max(poly[2]));
            let range = |a: f32, b: f32, lo: f32| (((a - lo) / cell).floor() as i32, ((b - lo) / cell).ceil() as i32);
            let ((x0, x1), (z0, z1)) = (range(a.x, b.x, lo.x), range(a.y, b.y, lo.y));
            for ix in x0..x1 {
                let strip = clip(&clip(&poly, 0, lo.x + ix as f32 * cell, 1.0), 0, lo.x + (ix + 1) as f32 * cell, -1.0);
                for iz in z0..z1 {
                    let piece = clip(&clip(&strip, 1, lo.y + iz as f32 * cell, 1.0), 1, lo.y + (iz + 1) as f32 * cell, -1.0);
                    let mut ids: Vec<u32> = Vec::with_capacity(piece.len());
                    for p in piece {
                        let key = [p.x, p.y].map(|v| (v * 1e4).round() as i32);
                        let id = *index.entry(key).or_insert_with(|| {
                            let top = height_at(t, p).unwrap_or(t[0].y);
                            let floor = floors.iter().filter_map(|f| height_at(f, p)).fold(top, f32::min);
                            columns.push(Column { x: p.x, z: p.y, floor, top, rise: 0.0, area: 0.0 });
                            columns.len() as u32 - 1
                        });
                        if ids.last() != Some(&id) && ids.first() != Some(&id) {
                            ids.push(id);
                        }
                    }
                    for i in 2..ids.len() {
                        triangles.push([ids[0], ids[i - 1], ids[i]]);
                    }
                }
            }
        }

        let at = |c: &Column| Vec2::new(c.x, c.z);
        for t in &triangles {
            let [a, b, c] = t.map(|i| at(&columns[i as usize]));
            let area = (b - a).perp_dot(c - a).abs() / 6.0;
            t.iter().for_each(|&i| columns[i as usize].area += area);
        }
        let border = open_edges(&triangles);
        let segments: Vec<[Vec2; 2]> = border.iter().map(|e| e.map(|i| at(&columns[i as usize]))).collect();
        let slope = params.max_angle.to_radians().tan();
        for c in &mut columns {
            let p = at(c);
            let d = segments.iter().map(|&[a, b]| segment_distance(p, a, b)).fold(f32::INFINITY, f32::min);
            c.rise = if d.is_finite() { (d * slope).min(params.max_delta) } else { 0.0 };
        }
        let mut heap = Heap { columns, triangles, border: if params.sides { border } else { Vec::new() }, content: 0.0 };
        let full = heap.volume(f32::MAX);
        heap.content = params.capacity.map_or(full, |c| full.min(c / 1000.0));
        (heap.content > 1e-6).then_some(heap)
    }

    /// Oberfläche einer Stütze, wenn der Rand auf Höhe `rim` liegt.
    fn height(c: &Column, rim: f32) -> f32 {
        (rim.min(c.top) + c.rise).max(c.floor)
    }

    fn volume(&self, rim: f32) -> f32 {
        self.columns.iter().map(|c| c.area * (Self::height(c, rim) - c.floor)).sum()
    }

    /// Inhalt bei 100 % in Litern.
    pub fn liters(&self) -> f32 {
        self.content * 1000.0
    }

    /// Höhen aller Stützen beim Füllgrad `level` (0..1).
    fn heights(&self, level: f32) -> Vec<f32> {
        let target = self.content * level.clamp(0.0, 1.0);
        let mut lo = self.columns.iter().map(|c| c.floor - c.rise).fold(f32::INFINITY, f32::min);
        let mut hi = self.columns.iter().map(|c| c.top).fold(f32::NEG_INFINITY, f32::max);
        for _ in 0..40 {
            let mid = (lo + hi) * 0.5;
            if self.volume(mid) < target { lo = mid } else { hi = mid }
        }
        let rim = if level <= 0.0 { f32::NEG_INFINITY } else { hi };
        self.columns.iter().map(|c| Self::height(c, rim)).collect()
    }

    /// Mesh im Raum des Volumen-Nodes. Leere Stellen sind zu Punkten zusammengefallen.
    pub fn mesh(&self, level: f32) -> HeapMesh {
        let h = self.heights(level);
        let p = |i: u32| Vec3::new(self.columns[i as usize].x, h[i as usize], self.columns[i as usize].z);
        let mut normals = vec![Vec3::ZERO; h.len()];
        for &[a, b, c] in &self.triangles {
            let n = (p(b) - p(a)).cross(p(c) - p(a));
            [a, b, c].iter().for_each(|&i| normals[i as usize] += n);
        }
        let mut out = HeapMesh::default();
        let mut push = |p: Vec3, n: Vec3, uv: [f32; 2]| {
            out.positions.push(p.to_array());
            out.normals.push(n.to_array());
            out.uvs.push(uv);
        };
        for t in &self.triangles {
            let wet = t.iter().any(|&i| h[i as usize] > self.columns[i as usize].floor + 1e-3);
            for &i in t {
                let v = p(if wet { i } else { t[0] });
                push(v, normals[i as usize].normalize_or(Vec3::Y), [v.x, v.z]);
            }
        }
        for &[a, b] in &self.border {
            let (ta, tb) = (p(a), p(b));
            let down = |i: u32| p(i).with_y(self.columns[i as usize].floor);
            let (fa, fb) = (down(a), down(b));
            let n = (tb - ta).with_y(0.0).cross(Vec3::Y).normalize_or(Vec3::X);
            for v in [fa, fb, tb, fa, tb, ta] {
                push(v, n, [if n.x.abs() > n.z.abs() { v.z } else { v.x }, v.y]);
            }
        }
        out
    }
}

/// Aussehen eines FillTypes aus `maps_fillTypes.xml`.
#[derive(Clone, Debug, PartialEq)]
pub struct FillLook {
    pub name: String,
    pub diffuse: PathBuf,
    pub normal: Option<PathBuf>,
    /// Kantenlänge einer Texturkachel in Metern.
    pub unit_size: f32,
}

/// FillTypes des Basegames mit eigener Textur für Füllflächen, in Dateireihenfolge.
pub fn fill_looks(map: &MapDocument) -> Vec<FillLook> {
    let Ok(doc) = Document::load(map.resolve_path("$data/maps/maps_fillTypes.xml")) else { return Vec::new() };
    doc.descendants(doc.root())
        .filter(|&t| doc.tag(t) == "fillType")
        .filter_map(|t| {
            let tex = doc.children(t).find(|&c| doc.tag(c) == "textures")?;
            Some(FillLook {
                name: doc.get(t, "name")?.into_owned(),
                diffuse: map.resolve_path(&doc.get(tex, "diffuse")?),
                normal: doc.get(tex, "normal").map(|n| map.resolve_path(&n)),
                unit_size: doc.get(tex, "unitSize").and_then(|v| v.trim().parse().ok()).filter(|&v| v > 0.0).unwrap_or(1.0),
            })
        })
        .collect()
}

/// Passender FillType: Angabe der XML, sonst der Name, der im Node steckt (`fillVolumeSilage`), sonst der erste.
pub fn default_look<'a>(looks: &'a [FillLook], fill_types: Option<&str>, node: &str) -> Option<&'a FillLook> {
    let named = fill_types.into_iter().flat_map(str::split_whitespace).find_map(|f| looks.iter().find(|l| l.name.eq_ignore_ascii_case(f)));
    let node = node.to_ascii_uppercase();
    // Heu heißt im Spiel DRYGRASS_WINDROW
    let hay = || looks.iter().find(|l| l.name == "DRYGRASS_WINDROW").filter(|_| node.contains("HAY"));
    named
        .or_else(|| looks.iter().filter(|l| node.contains(&l.name)).max_by_key(|l| l.name.len()))
        .or_else(hay)
        .or_else(|| looks.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARAMS: HeapParams = HeapParams { max_angle: 45.0, max_delta: 0.5, capacity: None, sides: true };

    /// Kasten 4 × 2 × 6 m (Boden bei y = 1), Boden um `slope` je Seite schmaler.
    fn tub(slope: f32) -> (Vec<[f32; 3]>, Vec<u32>) {
        let (x, z) = (2.0 - slope, 3.0 - slope);
        let p = vec![[-x, 1.0, -z], [x, 1.0, -z], [x, 1.0, z], [-x, 1.0, z], [-2.0, 3.0, -3.0], [2.0, 3.0, -3.0], [2.0, 3.0, 3.0], [-2.0, 3.0, 3.0]];
        let quads = [[0, 1, 2, 3], [7, 6, 5, 4], [4, 5, 1, 0], [5, 6, 2, 1], [6, 7, 3, 2], [7, 4, 0, 3]];
        (p, quads.iter().flat_map(|&[a, b, c, d]| [a, b, c, a, c, d]).collect())
    }

    fn heap(slope: f32, params: HeapParams) -> Heap {
        let (p, i) = tub(slope);
        Heap::from_triangles(&p, &i, params).unwrap()
    }

    fn content(h: &Heap, level: f32) -> f32 {
        h.columns.iter().zip(h.heights(level)).map(|(c, y)| c.area * (y - c.floor)).sum()
    }

    #[test]
    fn box_fills_flat_without_heap() {
        let h = heap(0.0, HeapParams { max_delta: 0.0, ..PARAMS });
        assert!((h.liters() - 48_000.0).abs() < 50.0, "{}", h.liters());
        assert!(h.heights(0.5).iter().all(|y| (y - 2.0).abs() < 1e-3));
        assert!(h.heights(0.0).iter().all(|y| (y - 1.0).abs() < 1e-3));
    }

    #[test]
    fn heap_respects_angle_delta_and_level() {
        for h in [heap(0.0, PARAMS), heap(0.8, PARAMS)] {
            for level in [0.1, 0.4, 0.75, 1.0] {
                let share = content(&h, level) / h.content;
                assert!((share - level).abs() < 0.01, "{level}: {share}");
            }
            let full = h.heights(1.0);
            let top = full.iter().copied().fold(0.0, f32::max);
            assert!((top - 3.5).abs() < 1e-3, "Deckel + maxDelta: {top}");
            for &[a, b, c] in &h.triangles {
                for (i, j) in [(a, b), (b, c), (c, a)] {
                    let (p, q) = (&h.columns[i as usize], &h.columns[j as usize]);
                    let run = Vec2::new(p.x - q.x, p.z - q.z).length();
                    assert!((full[i as usize] - full[j as usize]).abs() <= run * 1.001 + 1e-3, "steiler als 45°");
                }
            }
            // steigt überall monoton
            assert!(h.heights(0.3).iter().zip(h.heights(0.6)).all(|(a, b)| *a <= b + 1e-4));
        }
    }

    #[test]
    fn capacity_limits_the_content() {
        assert!((heap(0.0, HeapParams { capacity: Some(10_000.0), ..PARAMS }).liters() - 10_000.0).abs() < 1.0);
        let full = heap(0.0, PARAMS).liters();
        assert_eq!(heap(0.0, HeapParams { capacity: Some(1e9), ..PARAMS }).liters(), full);
    }

    /// Feste Vertexzahl (das Mesh wird auf der GPU überschrieben), Normalen passen zur Umlaufrichtung.
    #[test]
    fn mesh_keeps_its_size_and_faces_outward() {
        let h = heap(0.0, PARAMS);
        let n = h.mesh(1.0).positions.len();
        for level in [0.0, 0.2, 1.0] {
            let m = h.mesh(level);
            assert_eq!((m.positions.len(), m.normals.len(), m.uvs.len()), (n, n, n));
            for (p, nm) in m.positions.chunks_exact(3).zip(m.normals.chunks_exact(3)) {
                let [a, b, c] = [p[0], p[1], p[2]].map(Vec3::from);
                assert!((b - a).cross(c - a).dot(Vec3::from(nm[0])) >= -1e-6, "{p:?} {nm:?}");
            }
        }
        // Umgestülptes Volumen ergibt dasselbe
        let (p, mut i) = tub(0.0);
        i.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        assert_eq!(Heap::from_triangles(&p, &i, PARAMS).unwrap().mesh(1.0).positions.len(), n);
        // Seiten nur auf Wunsch
        assert!(heap(0.0, HeapParams { sides: false, ..PARAMS }).mesh(1.0).positions.len() < n);
    }

    #[test]
    fn meshes_without_volume_are_rejected() {
        assert!(Heap::from_triangles(&[], &[], PARAMS).is_none());
        let wall = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert!(Heap::from_triangles(&wall, &[0, 1, 2], PARAMS).is_none());
    }

    #[test]
    fn fill_type_is_guessed_from_xml_or_node() {
        let look = |n: &str| FillLook { name: n.into(), diffuse: PathBuf::new(), normal: None, unit_size: 1.0 };
        let looks = ["WHEAT", "SILAGE", "DRYGRASS_WINDROW"].map(look);
        let name = |t, n| default_look(&looks, t, n).unwrap().name.as_str();
        assert_eq!(name(Some("silage"), "x"), "SILAGE");
        assert_eq!(name(None, "fillVolumeSilage"), "SILAGE");
        assert_eq!(name(None, "fillVolumeHay"), "DRYGRASS_WINDROW");
        assert_eq!(name(Some("unknown"), "x"), "WHEAT");
    }

    /// Alle Haufen der Basegame-Gebäude lassen sich zerlegen.
    #[test]
    #[ignore]
    fn basegame_heaps() {
        use crate::placeable::{fill, PlaceableXml, XmlSource};
        let game = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25";
        let root = std::path::Path::new(game).join("data/placeables");
        let mut n = 0;
        for f in ["rudolfHormann/cowBarnMedium/cowBarnMedium", "rudolfHormann/cowBarnBig/cowBarnBig", "planET/bga250kw/bga250kw", "planET/bga99kw/bga99kw", "planET/bga500kw/bga500kw"] {
            let xml = PlaceableXml::load(&root.join(format!("{f}.xml")), XmlSource::User).unwrap();
            let mut xml_map = MapDocument::open(root.join(format!("{f}.i3d"))).unwrap();
            xml_map.set_placeable(Some(xml));
            let x = xml_map.placeable().unwrap();
            for p in fill::fill_planes(x.doc()).iter().filter(|p| p.kind == fill::FillKind::Heap) {
                let mesh = x.node(&xml_map, &p.node).and_then(|n| xml_map.mesh(n)).unwrap_or_else(|| panic!("{f} {}", p.node));
                let t = std::time::Instant::now();
                let h = Heap::new(mesh, HeapParams::read(x.doc(), p.el)).unwrap_or_else(|| panic!("{f} {}", p.node));
                let m = h.mesh(0.5);
                eprintln!("{f} {}: {:.0} l, {} Vertices, {:?}", p.node, h.liters(), m.positions.len(), t.elapsed());
                assert!(m.positions.len() < 120_000);
                n += 1;
            }
        }
        assert!(n >= 5, "{n}");
        assert!(fill_looks(&MapDocument::open(root.join("planET/bga99kw/bga99kw.i3d")).unwrap()).len() > 25);
    }
}
