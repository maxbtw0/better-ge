//! Erzeugt tests/T9_groundDetail aus tests/T3_localTerrain_cultivatedSquare (alle Pfade lokal → Speichern im GE sicher):
//! Testraster des Feldbodens (DetailLayer terrainDetail) auf dem größten Feld von mapUS, zum Vergleich unseres
//! Feldboden-Renderings mit dem GE. Zeilen (Süd → Nord, je 12 m, 2 m Grasstreifen dazwischen): GroundType 1–15.
//! Spalten (West → Ost, je 12 m): GroundAngle 0, 2, 4, 6, danach Spraytyp 1–6 bei Winkel 0.
//! Protokoll: docs/ge-tests.md (T9). Aufruf (Repo-Root): cargo run --release -p scene --example make_t9
use std::path::Path;

use scene::MapDocument;

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else if !e.file_name().to_string_lossy().ends_with(".cache") {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

/// Spalten: (Winkel, Spray).
const COLUMNS: [(u32, u32); 10] = [(0, 0), (2, 0), (4, 0), (6, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (0, 6)];
const CELL: f32 = 12.0;
const GAP: f32 = 2.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let src = Path::new("tests/T3_localTerrain_cultivatedSquare");
    let out = Path::new("tests/T9_groundDetail");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(src, out)?;
    // T3 hat ein gegrubbertes Quadrat in densityMap_ground → Basegame-Original zurück
    let game = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data/maps/mapUS/data/densityMap_ground.gdm");
    std::fs::copy(&game, out.join("data/densityMap_ground.gdm"))?;

    let path = out.join("mapUS.i3d");
    let mut map = MapDocument::open(&path)?;
    let frame = map.terrain_frame().ok_or("kein Terrain")?;
    let def = map.plane_def_by_name("terrainDetail").ok_or("terrainDetail")?;
    let group = |name: &str, fallback: (u32, u32)| def.group(name).map_or(fallback, |g| (g.first_channel, g.num_channels));
    let (tf, tn) = group("GroundType", (0, 4));
    let (af, an) = group("GroundAngle", (4, 3));
    let (sf, sn) = group("Spraytype", (7, 3));
    map.load_plane(def.file_id)?;
    let n = map.plane(def.file_id).ok_or("Plane")?.width();
    let texel = frame.size / n as f32;

    // größtes Feld als (meist ebener, freier) Untergrund
    let set = map.field_set();
    let big = set.fields.iter().filter(|f| f.points.len() >= 3).max_by(|a, b| a.area_ha().total_cmp(&b.area_ha())).ok_or("keine Felder")?;
    let xz = big.polygon_xz();
    let c = xz.iter().copied().sum::<scene::glam::Vec2>() / xz.len() as f32;
    let (w, h) = (COLUMNS.len() as f32 * CELL, 15.0 * (CELL + GAP));
    let (x0, z0) = (c.x - w / 2.0, c.y - h / 2.0);
    println!("Raster {w:.0} × {h:.0} m, Mitte x {:.0}, z {:.0} (Feld {}, {:.1} ha)", c.x, c.y, big.name, big.area_ha());

    let px = |v: f32| ((v + frame.size / 2.0) / texel).round().max(0.0) as usize;
    let mut total = 0;
    for t in 1..=15u32 {
        let rz = z0 + (t - 1) as f32 * (CELL + GAP);
        for (ci, &(angle, spray)) in COLUMNS.iter().enumerate() {
            let rx = x0 + ci as f32 * CELL;
            let rect = [px(rx), px(rz), px(rx + CELL) - px(rx), px(rz + CELL) - px(rz)];
            total += map.edit_plane(def.file_id, "T9", rect, |img, [x, y, w, h]| {
                for yy in y..y + h {
                    for xx in x..x + w {
                        img.set_bits(xx, yy, tf, tn, t);
                        img.set_bits(xx, yy, af, an, angle);
                        img.set_bits(xx, yy, sf, sn, spray);
                    }
                }
            })?;
        }
    }
    println!("{total} Texel gesetzt (Texel {texel} m)");
    println!("Kamera: --camera {:.0},{:.0},{:.0},0,-35", c.x, 0.0, z0 - 25.0);
    let rep = map.save(&path)?;
    println!("Gespeichert: {} (+ {} Planes)", rep.i3d.display(), rep.planes.len());
    Ok(())
}
