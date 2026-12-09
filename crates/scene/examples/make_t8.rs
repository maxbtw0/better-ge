//! Erzeugt tests/T8_fields aus tests/T3_localTerrain_cultivatedSquare (alle Pfade lokal → Speichern im GE sicher):
//! ein neues, schiefes und konkaves Feld an einer Stelle mit vielen Steinen und Büschen; Boden „Cultivated“,
//! Farmland = Index + 1, Clear Foliage (alle FoliageMultiLayer). Protokoll: docs/ge-tests.md (T8).
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t8
use std::path::Path;

use scene::glam::{Vec2, Vec3};
use scene::{MapDocument, PlaneKind};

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

/// Minimale Mod-Struktur, damit das GE-MapToolkit (seit 10.0.12) die Map annimmt: modDesc.xml (bis 3 Ebenen über
/// der i3d gesucht) → `<maps><map configFilename>` → Map-XML mit `<filename>` (i3d) und `<fields filename>`.
fn write_mod(out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let game = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data/maps/mapUS");
    let xml = std::fs::read_to_string(game.join("mapUS.xml"))?;
    let xml = xml
        .replace("<filename>$data/maps/mapUS/mapUS.i3d</filename>", "<filename>mapUS.i3d</filename>")
        .replace(r#"<fields filename="$data/maps/mapUS/config/fields.xml" />"#, r#"<fields filename="config/fields.xml" />"#);
    assert!(xml.contains("<filename>mapUS.i3d</filename>") && xml.contains(r#"<fields filename="config/fields.xml" />"#), "mapUS.xml hat sich geändert");
    std::fs::write(out.join("mapUS.xml"), xml)?;
    std::fs::create_dir_all(out.join("config"))?;
    std::fs::copy(game.join("config/fields.xml"), out.join("config/fields.xml"))?;
    std::fs::write(
        out.join("modDesc.xml"),
        r#"<?xml version="1.0" encoding="utf-8" standalone="no"?>
<modDesc descVersion="97">
    <author>bettereditor</author>
    <version>1.0.0.0</version>
    <title>
        <en>bettereditor T8 fields</en>
    </title>
    <description>
        <en>GE-Test T8 (Field Toolkit) - nur zum Testen im GIANTS Editor</en>
    </description>
    <multiplayer supported="false"/>
    <maps>
        <map id="T8_fields" className="Mission00" filename="$dataS/scripts/missions/mission00.lua" configFilename="mapUS.xml">
            <title>
                <en>T8 fields</en>
            </title>
            <description>
                <en>GE-Test T8</en>
            </description>
            <iconFilename>$data/maps/mapUS/textures/ui/overview.png</iconFilename>
        </map>
    </maps>
</modDesc>
"#,
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let src = Path::new("tests/T3_localTerrain_cultivatedSquare");
    let out = Path::new("tests/T8_fields");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    copy_dir(src, out)?;
    // T3 hat ein gegrubbertes Quadrat in densityMap_ground → Basegame-Original zurück
    let game = Path::new(scene::paths::DEFAULT_GAME_DIR).join("data/maps/mapUS/data/densityMap_ground.gdm");
    std::fs::copy(&game, out.join("data/densityMap_ground.gdm"))?;

    write_mod(out)?;

    let path = out.join("mapUS.i3d");
    let mut map = MapDocument::open(&path)?;
    let frame = map.terrain_frame().ok_or("kein Terrain")?;
    let defs = map.plane_defs();
    let stones = defs.iter().find(|d| d.foliage_types == ["stone"]).ok_or("stones")?.file_id;
    let bushes = defs.iter().find(|d| d.kind == PlaneKind::Foliage && d.foliage_types.iter().any(|t| t.starts_with("decoBush"))).ok_or("decoBush")?.file_id;
    let farm = map.plane_def_by_name("farmlands").ok_or("farmlands")?.file_id;
    for id in [stones, bushes, farm] {
        map.load_plane(id)?;
    }
    // 64-m-Blöcke: Anteil Steine und Büsche, nur außerhalb bestehender Felder
    let set = map.field_set();
    let count = |id: u32, c: Vec2| {
        let img = map.plane(id).unwrap();
        let n = img.width();
        let t = frame.size / n as f32;
        let (x0, y0) = (((c.x - 32.0 + frame.size / 2.0) / t) as usize, ((c.y - 32.0 + frame.size / 2.0) / t) as usize);
        let k = (64.0 / t) as usize;
        let mut hit = 0usize;
        for y in y0..(y0 + k).min(n) {
            for x in x0..(x0 + k).min(n) {
                hit += (img.get(x, y) != 0) as usize;
            }
        }
        hit as f32 / (k * k) as f32
    };
    let mut best = (0.0f32, Vec2::ZERO);
    let mut z = -960.0;
    while z < 960.0 {
        let mut x = -960.0;
        while x < 960.0 {
            let c = Vec2::new(x, z);
            let near_field = set.fields.iter().any(|f| f.polygon_xz().iter().any(|p| p.distance(c) < 120.0));
            if !near_field {
                let s = count(stones, c).min(count(bushes, c));
                if s > best.0 {
                    best = (s, c);
                }
            }
            x += 64.0;
        }
        z += 64.0;
    }
    let c = best.1;
    println!("Stelle: x {:.0}, z {:.0} (Steine/Büsche min. {:.0} %)", c.x, c.y, best.0 * 100.0);

    // schiefes, konkaves Polygon mit spitzer Ecke (Rasterregel an schrägen Kanten prüfbar)
    let offs = [(-28.0, -25.0), (25.0, -29.0), (31.0, -3.0), (12.0, 4.0), (21.0, 27.0), (-9.0, 18.0), (-27.0, 23.0)];
    let dem = terrain::png_io::load_heightmap(map.resolve_path("data/dem.png"))?;
    let height = |x: f32, z: f32| {
        let n = dem.width as f32;
        let px = ((x + frame.size / 2.0) / frame.size * (n - 1.0)).round().clamp(0.0, n - 1.0) as usize;
        let pz = ((z + frame.size / 2.0) / frame.size * (n - 1.0)).round().clamp(0.0, n - 1.0) as usize;
        dem.get(px, pz) as f32 / 65535.0 * 255.0
    };
    let pts: Vec<Vec3> = offs.iter().map(|&(dx, dz)| Vec3::new(c.x + dx, height(c.x + dx, c.y + dz), c.y + dz)).collect();
    let xz: Vec<Vec2> = pts.iter().map(|p| Vec2::new(p.x, p.z)).collect();
    let l = scene::fields::geom::polylabel(&xz, 0.5).unwrap();
    let field = map.create_field(&pts, Vec3::new(l.x, height(l.x, l.y), l.y))?;
    map.rename_field(field, "fieldT8")?;
    let g = map.paint_field_ground(&[field], 2)?;
    let f = map.paint_field_farmlands(&[field])?;
    let fol = map.clear_field_foliage(&[field])?;
    let index = map.field_set().by_node(field).unwrap().index;
    println!("Feld fieldT8 (Index {index} → Farmland {}), {:.2} ha", index + 1, map.field_set().by_node(field).unwrap().area_ha());
    println!("Boden {} px, Farmland {} px, Foliage: {:?}", g.pixels, f.pixels, fol);
    map.selection.set([field]);
    let rep = map.save(&path)?;
    println!("Gespeichert: {} (+ {} Planes)", rep.i3d.display(), rep.planes.len());
    match scene::fields::config::find_fields_config(&map) {
        Some((x, f)) => println!("Map-XML {} → fields.xml {} (existiert: {})", x.display(), f.display(), f.exists()),
        None => println!("WARNUNG: keine Map-XML gefunden"),
    }
    Ok(())
}
