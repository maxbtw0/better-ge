//! Navigationsmesh-Erzeugung wie im GIANTS Editor.
//!
//! Der GE nutzt Recast (Mikko Mononen, zlib-Lizenz). Dieses Crate bildet dieselbe Pipeline nach:
//! Dreiecke voxelisieren → Hindernisse und Kanten filtern → um den Agentenradius schrumpfen → Regionen
//! (Wasserscheide) → Umrisse vereinfachen → konvexe Polygone mit Nachbarn.
//! Parameter und Abweichungen: `docs/format/navmesh.md`.

#[macro_use]
extern crate i18n;

mod contour;
mod field;
mod poly;
mod region;

/// Höchste Eckenzahl eines Polygons (GE).
pub const MAX_POLY_VERTS: usize = 6;
/// Nachbar-Eintrag für eine Randkante.
pub const NO_NEIGHBOUR: u16 = 0xFFFF;

/// Einstellungen wie im GE-Dialog „Navigation Mesh erstellen“ (Längen in Metern, Winkel in Grad).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub cell_size: f32,
    pub cell_height: f32,
    pub agent_height: f32,
    pub agent_radius: f32,
    pub agent_max_climb: f32,
    pub agent_max_slope: f32,
    /// Zusammenhängende Flächen darunter entfallen (m²).
    pub min_region_size: f32,
    /// Regionen bis zu dieser Größe werden mit Nachbarn verschmolzen (m²).
    pub merge_region_size: f32,
    pub max_edge_length: f32,
    /// Erlaubte Abweichung der vereinfachten Umrisse in Zellen.
    pub max_edge_error: f32,
}

impl Default for Params {
    /// Vorgaben des GE-Dialogs (10.0.14).
    fn default() -> Self {
        Self {
            cell_size: 0.3,
            cell_height: 0.2,
            agent_height: 2.0,
            agent_radius: 0.3,
            agent_max_climb: 0.9,
            agent_max_slope: 45.0,
            min_region_size: 25.0,
            merge_region_size: 20.0,
            max_edge_length: 12.0,
            max_edge_error: 1.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poly {
    pub vertices: Vec<u16>,
    /// Nachbar-Polygon je Kante, [`NO_NEIGHBOUR`] am Rand.
    pub neighbours: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NavMesh {
    pub bb_min: [f32; 3],
    pub bb_max: [f32; 3],
    pub vertices: Vec<[f32; 3]>,
    pub polys: Vec<Poly>,
}

impl NavMesh {
    /// Begehbare Fläche in m² (Grundriss).
    pub fn area(&self) -> f32 {
        area(&self.vertices, self.polys.iter().map(|p| p.vertices.as_slice()))
    }
}

/// Grundfläche konvexer Polygone.
pub fn area<'a>(vertices: &[[f32; 3]], polys: impl Iterator<Item = &'a [u16]>) -> f32 {
    let tri = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])).abs() * 0.5;
    polys
        .map(|p| {
            let v = |i: usize| vertices[p[i] as usize];
            (2..p.len()).map(|i| tri(v(0), v(i - 1), v(i))).sum::<f32>()
        })
        .sum()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Keine Dreiecke übergeben.
    NoTriangles,
    /// Ein Parameter ist unbrauchbar (Name).
    InvalidParameter(&'static str),
    /// Zu viele Zellen, die Zellgröße passt nicht zur Fläche.
    GridTooLarge { width: u64, height: u64 },
    /// Nichts begehbar: zu steil, zu niedrig, oder alles vom Radius bzw. der Mindestgröße entfernt.
    Empty,
    /// Mehr Ecken oder Polygone, als das Format (u16) fasst.
    TooComplex,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoTriangles => write!(f, "{}", t!("no triangles found for the navigation mesh")),
            Error::InvalidParameter(p) => write!(f, "{}", t!("invalid value for “{p}”")),
            Error::GridTooLarge { width, height } => {
                write!(f, "{}", t!("Grid too large ({width} × {height} cells), increase the cell size or choose less area"))
            }
            Error::Empty => write!(f, "{}", t!("no walkable area left")),
            Error::TooComplex => write!(f, "{}", t!("too many polygons for one navigation mesh, increase the cell size")),
        }
    }
}

impl std::error::Error for Error {}

/// Obergrenze für das Raster (rund 1,5 GB Speicher), reicht für 1200 × 1200 m bei 0,3 m.
const MAX_CELLS: u64 = 16_000_000;

pub(crate) const DIR_X: [i32; 4] = [-1, 0, 1, 0];
pub(crate) const DIR_Y: [i32; 4] = [0, 1, 0, -1];

/// Erzeugt ein Navigationsmesh aus Dreiecken in Weltkoordinaten (Vorderseite oben, wie im GE gerendert).
pub fn build(vertices: &[[f32; 3]], triangles: &[[u32; 3]], p: &Params) -> Result<NavMesh, Error> {
    for (v, name) in [(p.cell_size, t!("Cell size")), (p.cell_height, t!("Cell height"))] {
        if !(v.is_finite() && v > 0.0) {
            return Err(Error::InvalidParameter(name));
        }
    }
    for (v, name) in [
        (p.agent_height, t!("Height")),
        (p.agent_radius, t!("Radius")),
        (p.agent_max_climb, t!("Max. climb")),
        (p.agent_max_slope, t!("Slope limit")),
        (p.min_region_size, t!("Min. region size")),
        (p.merge_region_size, t!("Merged region size")),
        (p.max_edge_length, t!("Max. edge length")),
        (p.max_edge_error, t!("Max. edge error")),
    ] {
        if !(v.is_finite() && v >= 0.0) {
            return Err(Error::InvalidParameter(name));
        }
    }
    if triangles.is_empty() {
        return Err(Error::NoTriangles);
    }
    let (mut bb_min, mut bb_max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in vertices {
        for k in 0..3 {
            bb_min[k] = bb_min[k].min(v[k]);
            bb_max[k] = bb_max[k].max(v[k]);
        }
    }
    let cells = |k: usize| ((bb_max[k] - bb_min[k]) / p.cell_size + 0.5) as u64;
    let (width, height) = (cells(0), cells(2));
    if width.max(height) >= 0xFFFF || width * height > MAX_CELLS {
        return Err(Error::GridTooLarge { width, height });
    }
    let walkable_height = (p.agent_height / p.cell_height).ceil() as i32;
    // Recast empfiehlt hier Abrunden, der GE rundet auf
    let walkable_climb = (p.agent_max_climb / p.cell_height).ceil() as i32;
    let walkable_radius = (p.agent_radius / p.cell_size).ceil() as i32;

    let mut hf = field::Heightfield::new(width as i32, height as i32, bb_min, bb_max, p.cell_size, p.cell_height);
    let threshold = p.agent_max_slope.to_radians().cos();
    for t in triangles {
        let v = t.map(|i| vertices[i as usize]);
        hf.rasterize(v, field::is_walkable(&v, threshold));
    }
    hf.filter_low_hanging_obstacles(walkable_climb);
    hf.filter_ledges(walkable_height, walkable_climb);
    hf.filter_low_height(walkable_height);
    let mut chf = field::CompactField::new(&hf, walkable_height, walkable_climb);
    drop(hf);
    chf.erode(walkable_radius);
    chf.build_distance_field();
    let cells = |area: f32| (area / (p.cell_size * p.cell_size)) as i32;
    region::build(&mut chf, cells(p.min_region_size), cells(p.merge_region_size));
    let contours = contour::build(&chf, p.max_edge_error, (p.max_edge_length / p.cell_size) as i32);
    let (grid, polys) = poly::build(&contours).ok_or(Error::TooComplex)?;
    if polys.is_empty() {
        return Err(Error::Empty);
    }
    let vertices = grid
        .iter()
        .map(|v| {
            [
                bb_min[0] + v[0] as f32 * p.cell_size,
                bb_min[1] + v[1] as f32 * p.cell_height,
                bb_min[2] + v[2] as f32 * p.cell_size,
            ]
        })
        .collect();
    Ok(NavMesh { bb_min, bb_max, vertices, polys })
}
