//! Erzeugt tests/T17_collision_cooking: mapUS mit ausschließlich selbst gekochten Kollisionsdaten.
//! Alle `tm`/`cm`-Attachments werden entfernt und beim Speichern von `scene::cooking` neu berechnet.
//! Erwartung im GE: keine Warnung „Mesh Cooking“, Kollisionen wie im Original.
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t17 [-- tests/<Ordner>]
use scene::MapDocument;
use shapes::{Entity, MeshTrailer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arg = std::env::args().nth(1);
    let out = std::path::Path::new(arg.as_deref().unwrap_or("tests/T17_collision_cooking"));
    if out.exists() {
        return Err(format!("{} existiert bereits – nicht überschreiben", out.display()).into());
    }
    let mut map = MapDocument::open("mapUS.i3d")?;
    let shapes = map.shapes_mut().ok_or("keine Shapes")?;
    let mut removed = 0;
    for e in &mut shapes.entities {
        if let Entity::Mesh(m) = e {
            if let MeshTrailer::Attachments(a) = &mut m.trailer {
                removed += a.len();
                a.clear();
            }
        }
    }
    std::fs::create_dir_all(out)?;
    let t = std::time::Instant::now();
    let report = map.save(out.join("mapUS.i3d"))?;
    println!(
        "{removed} Attachments entfernt, gekocht: {} tm + {} cm in {:.1} s",
        report.cooked.triangle_meshes,
        report.cooked.convex_hulls,
        t.elapsed().as_secs_f64()
    );
    for f in ["mapUS.i3d.terrain.lod.type.cache", "mapUS.i3d.terrain.nmap.cache", "mapUS.i3d.terrain.occluders.cache"] {
        if std::path::Path::new(f).exists() {
            std::fs::copy(f, out.join(f))?;
        }
    }
    Ok(())
}
