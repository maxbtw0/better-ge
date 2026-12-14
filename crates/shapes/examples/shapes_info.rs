//! Prints statistics of a `.i3d.shapes` file.
//! `cargo run -p shapes --release --example shapes_info -- mapUS.i3d.shapes [--list] [--splines] [--slots]`

use std::collections::BTreeMap;
use std::time::Instant;

use shapes::{Entity, MeshTrailer, ShapesFile};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: shapes_info <file.i3d.shapes> [--list]");
        std::process::exit(2);
    };
    let rest: Vec<String> = args.collect();
    let list = rest.iter().any(|a| a == "--list");
    let dump_splines = rest.iter().any(|a| a == "--splines");
    let dump_slots = rest.iter().any(|a| a == "--slots");
    let t = Instant::now();
    let file = match ShapesFile::load(&path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    println!("{path}: version {}, seed {}, {} entities, loaded in {:?}", file.version, file.seed, file.entities.len(), t.elapsed());

    let mut types: BTreeMap<i32, usize> = BTreeMap::new();
    let mut options: BTreeMap<u32, usize> = BTreeMap::new();
    let mut att_flags: BTreeMap<u32, usize> = BTreeMap::new();
    let (mut verts, mut tris, mut u32_meshes, mut subsets) = (0usize, 0usize, 0usize, 0usize);
    for e in &file.entities {
        *types.entry(e.entity_type()).or_default() += 1;
        if let Entity::Mesh(m) = e {
            verts += m.num_vertices();
            tris += m.num_triangles();
            subsets += m.subsets.len();
            u32_meshes += matches!(m.indices, shapes::Indices::U32(_)) as usize;
            *options.entry(m.options).or_default() += 1;
            if let MeshTrailer::Attachments(a) = &m.trailer {
                for a in a {
                    *att_flags.entry(a.flags).or_default() += 1;
                }
            }
        }
        if let (true, Entity::Mesh(m)) = (dump_slots, e) {
            if let Some(s) = m.material_slots.as_ref().filter(|s| s.iter().any(|n| !n.is_empty())) {
                println!("  slots id {:>6} {}: {s:?}", m.id, m.name);
            }
        }
        if list {
            println!("  type {} id {:>6} {}", e.entity_type(), e.id().map_or("-".into(), |i| i.to_string()), e.name().unwrap_or("?"));
        }
    }
    println!("entity types: {types:?}");
    println!("meshes: {verts} vertices, {tris} triangles, {subsets} subsets, {u32_meshes} with u32 indices");
    let mut opts: Vec<_> = options.into_iter().collect();
    opts.sort_by(|a, b| b.1.cmp(&a.1));
    println!("options: {}", opts.iter().map(|(o, n)| format!("{o:#x}:{n}")).collect::<Vec<_>>().join(" "));
    println!("attachment flags: {att_flags:?}");
    println!("splines: {}, navmeshes: {}", file.splines().count(), file.navmeshes().count());
    if dump_splines {
        for s in file.splines() {
            println!("spline {} \"{}\" {:?} flags1={} flags2={:?} tail={}B", s.id, s.name, s.kind, s.flags1, s.flags2, s.tail.len());
            for p in &s.points {
                println!("    {} {} {}", p[0], p[1], p[2]);
            }
        }
    }
}
