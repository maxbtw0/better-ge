//! `*.terrain.occluders.cache`: vereinfachtes Gelände, mit dem die Engine Verdecktes aussortiert.
//!
//! Fehlt die Datei, meldet das Spiel „Missing terrain occluder cache“ und bleibt beim Laden minutenlang stehen.
//! Aufbau in `docs/format/terrain.md`.

use crate::{Error, Grid, Result};

const VERSION: u32 = 3;
/// Höhenwerte je Kachel (`occPatchSize` − 1) und je Zelle unseres Netzes.
const TILE: usize = 64;
const CELL: usize = 16;

/// Dreiecksnetz in Weltkoordinaten.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<u16>,
}

/// Rand einer Kachel: (x, z, Höhe) ab der Ecke des Geländes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub points: Vec<[f32; 3]>,
    /// Punkte an den Ecken (0, 0), (1, 0), (1, 1), (0, 1).
    pub corners: [u16; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Occluders {
    /// Kacheln je Seite.
    pub tiles: u32,
    /// `occNumLODs`
    pub lods: u32,
    /// Ohne LODs je Kachel (zeilenweise): Gelände, Lückenfüller zur nächsten Zeile, zur nächsten Spalte.
    pub meshes: Vec<Mesh>,
    pub outlines: Vec<Outline>,
}

struct Reader<'a>(&'a [u8], usize);

impl Reader<'_> {
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let part = self.0.get(self.1..self.1 + N).ok_or(Error::Truncated { what: "occluders", offset: self.1 })?;
        self.1 += N;
        Ok(part.try_into().unwrap())
    }

    fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn points(&mut self) -> Result<Vec<[f32; 3]>> {
        (0..self.u32()?).map(|_| Ok([self.u32()?, self.u32()?, self.u32()?].map(f32::from_bits))).collect()
    }
}

impl Occluders {
    pub fn read(bytes: &[u8]) -> Result<Occluders> {
        let mut r = Reader(bytes, 0);
        let (version, tiles, lods) = (r.u32()?, r.u32()?, r.u32()?);
        if version != VERSION {
            return Err(Error::Invalid(format!("occluder version {version}")));
        }
        let mut meshes = Vec::new();
        // Der zweite Teil beginnt mit eigenem Kopf. Ein Netz mit so vielen Punkten hätte hier Koordinaten.
        let head = [tiles, tiles, lods + 1];
        loop {
            let at = r.1;
            if [r.u32()?, r.u32()?, r.u32()?] == head {
                break;
            }
            r.1 = at;
            let vertices = r.points()?;
            let indices = (0..r.u32()?).map(|_| r.u16()).collect::<Result<_>>()?;
            meshes.push(Mesh { vertices, indices });
        }
        let mut outlines = Vec::new();
        while r.1 < bytes.len() {
            outlines.push(Outline { points: r.points()?, corners: [r.u16()?, r.u16()?, r.u16()?, r.u16()?] });
        }
        Ok(Occluders { tiles, lods, meshes, outlines })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
        let points = |out: &mut Vec<u8>, list: &[[f32; 3]]| {
            word(out, list.len() as u32);
            list.iter().flatten().for_each(|v| out.extend(v.to_le_bytes()));
        };
        [VERSION, self.tiles, self.lods].into_iter().for_each(|v| word(&mut out, v));
        for m in &self.meshes {
            points(&mut out, &m.vertices);
            word(&mut out, m.indices.len() as u32);
            m.indices.iter().for_each(|i| out.extend(i.to_le_bytes()));
        }
        [self.tiles, self.tiles, self.lods + 1].into_iter().for_each(|v| word(&mut out, v));
        for o in &self.outlines {
            points(&mut out, &o.points);
            o.corners.iter().for_each(|i| out.extend(i.to_le_bytes()));
        }
        out
    }

    /// Netz ohne LODs (`occNumLODs="0"`) unter dem Gelände: Es verdeckt nie etwas Sichtbares. `None` bei Größen, die
    /// sich nicht in Kacheln teilen lassen.
    pub fn build(heights: &Grid<u16>, height_scale: f32, spacing: f32) -> Option<Occluders> {
        let size = heights.width.checked_sub(1)?;
        if heights.height != heights.width || size == 0 || size % TILE != 0 {
            return None;
        }
        let (tiles, cells) = (size / TILE, size / CELL);
        let lowest = Grid::from_vec(cells, cells, (0..cells * cells).map(|i| {
            let (cx, cz) = (i % cells * CELL, i / cells * CELL);
            (cz..=cz + CELL).flat_map(|z| (cx..=cx + CELL).map(move |x| (x, z))).map(|(x, z)| heights.get(x, z)).min().unwrap_or(0)
        }).collect());
        // Jeder Punkt so tief wie die tiefste Stelle aller Zellen um ihn: Kein Dreieck ragt aus dem Gelände.
        let height = |x: usize, z: usize| {
            let around = |v: usize| v.saturating_sub(1)..(v + 1).min(cells);
            let low = around(z).flat_map(|cz| around(x).map(move |cx| (cx, cz))).map(|(cx, cz)| lowest.get(cx, cz)).min().unwrap_or(0);
            low as f32 * height_scale / u16::MAX as f32
        };
        let (cell, half) = (CELL as f32 * spacing, size as f32 * spacing * 0.5);
        let vertex = |x: usize, z: usize| [x as f32 * cell - half, height(x, z), z as f32 * cell - half];
        let n = TILE / CELL;
        // Benachbarte Kacheln teilen ihre Randpunkte, der Lückenfüller hat keine Fläche.
        let seam = |x: usize, z: usize, along_x: bool| Mesh {
            vertices: (0..=n).map(|i| if along_x { vertex(x + i, z) } else { vertex(x, z + i) }).flat_map(|v| [v, v]).collect(),
            indices: (0..n as u16).flat_map(|i| [0, 1, 2, 1, 3, 2].map(|k| 2 * i + k)).collect(),
        };
        let (mut meshes, mut outlines) = (Vec::new(), Vec::new());
        for tz in 0..tiles {
            for tx in 0..tiles {
                let (x, z) = (tx * n, tz * n);
                let vertices = (0..=n).flat_map(|j| (0..=n).map(move |i| (i, j))).map(|(i, j)| vertex(x + i, z + j)).collect();
                let at = |i: usize, j: usize| (j * (n + 1) + i) as u16;
                let indices = (0..n * n).flat_map(|c| {
                    let (i, j) = (c % n, c / n);
                    [at(i, j), at(i, j + 1), at(i + 1, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)]
                }).collect();
                meshes.push(Mesh { vertices, indices });
                if tz + 1 < tiles {
                    meshes.push(seam(x, z + n, true));
                }
                if tx + 1 < tiles {
                    meshes.push(seam(x + n, z, false));
                }
                let ring = (0..n).map(|i| (0, n - i)).chain((0..n).map(|i| (i, 0))).chain((0..n).map(|i| (n, i))).chain((0..n).map(|i| (n - i, n)));
                let points = ring.map(|(i, j)| [(x + i) as f32 * cell, (z + j) as f32 * cell, height(x + i, z + j)]).collect();
                outlines.push(Outline { points, corners: [n, 2 * n, 3 * n, 0].map(|v| v as u16) });
            }
        }
        Some(Occluders { tiles: tiles as u32, lods: 0, meshes, outlines })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basegame_file_survives_byte_for_byte() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../mapUS.i3d.terrain.occluders.cache");
        let Ok(bytes) = std::fs::read(file) else { return };
        let o = Occluders::read(&bytes).unwrap();
        assert_eq!((o.tiles, o.lods, o.outlines.len()), (32, 1, 2048));
        assert!(o.write() == bytes);
    }

    #[test]
    fn built_mesh_stays_below_the_terrain() {
        let size = 193;
        let heights = Grid::from_vec(size, size, (0..size * size).map(|i| {
            let (x, z) = ((i % size) as f32, (i / size) as f32);
            (20000.0 + 9000.0 * (x * 0.07).sin() * (z * 0.05).cos() + if x > 90.0 { 6000.0 } else { 0.0 }) as u16
        }).collect());
        let o = Occluders::build(&heights, 255.0, 1.0).unwrap();
        assert_eq!(Occluders::read(&o.write()).unwrap(), o);
        // Wie im Spiel: 3 × 3 Kacheln und 2 · 3 · 2 Lückenfüller.
        assert_eq!((o.tiles, o.meshes.len(), o.outlines.len()), (3, 9 + 12, 9));
        let mut area = 0.0;
        for t in o.meshes.iter().flat_map(|m| m.indices.chunks(3).map(|t| t.iter().map(|&i| m.vertices[i as usize]).collect::<Vec<_>>())) {
            let (a, b, c) = (t[0], t[1], t[2]);
            // Oberseite zeigt nach oben wie im Basegame.
            let up = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
            assert!(up >= 0.0);
            area += up / 2.0;
            for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.3, 0.3), (0.5, 0.5), (0.1, 0.7)] {
                let p: [f32; 3] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u + (c[i] - a[i]) * v);
                let ground = heights.get((p[0] + 96.0).round() as usize, (p[2] + 96.0).round() as usize) as f32 * 255.0 / 65535.0;
                assert!(p[1] <= ground + 0.001, "{p:?} {ground}");
            }
        }
        assert_eq!(area, 192.0 * 192.0);
        for (i, o) in o.outlines.iter().enumerate() {
            let (x, z) = ((i % 3 * 64) as f32, (i / 3 * 64) as f32);
            let corners = o.corners.map(|c| [o.points[c as usize][0] - x, o.points[c as usize][1] - z]);
            assert_eq!(corners, [[0.0, 0.0], [64.0, 0.0], [64.0, 64.0], [0.0, 64.0]]);
        }
        assert!(Occluders::build(&Grid::new(100, 100), 255.0, 1.0).is_none());
    }
}
