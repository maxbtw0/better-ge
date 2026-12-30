//! mapUS (repo root, basegame copy): load, counts, shape resolution, timings, undo/redo and save identity.
//! Skipped with a note if `mapUS.i3d`/`mapUS.i3d.shapes` are missing.

mod common;

use std::time::Instant;

use glam::Vec3;
use scene::{Command, ExtractOptions, MapDocument, NodeKind, OpenOptions, SaveOptions, Transform};

fn load() -> Option<MapDocument> {
    let i3d = common::repo_file("mapUS.i3d")?;
    common::repo_file("mapUS.i3d.shapes")?;
    let t = Instant::now();
    let m = MapDocument::open(&i3d).expect("open mapUS");
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let lt = m.load_timings();
    println!(
        "BENCH mapUS open: total {ms:.0} ms (i3d read+parse {:.0} ms || shapes {:.0} ms, scenegraph {:.1} ms, tables {:.1} ms)",
        lt.read_parse_i3d_ms, lt.shapes_ms, lt.graph_ms, lt.tables_ms
    );
    Some(m)
}

#[test]
fn map_us_load_counts_and_shapes() {
    let Some(mut m) = load() else { return };
    let shapes: Vec<_> = m.nodes().iter().filter(|&&n| m.kind(n) == NodeKind::Shape).collect();
    assert_eq!(shapes.len(), 87_328);
    println!("scene nodes: {}", m.node_count());
    assert_eq!(m.node_count(), 87_328 + 57_826 + 16_465 + 2_026 + 77 + 4 + 1 + 1);

    let all = m.render_instances(&ExtractOptions::ALL);
    assert_eq!(all.len(), 87_328);
    let sf = m.shapes().expect("shapes loaded");
    let missing: Vec<u32> = all.iter().map(|i| i.shape_id).filter(|&id| m.shape_entity(id).is_none()).collect();
    assert!(missing.is_empty(), "{} unresolved shapeIds, e.g. {:?}", missing.len(), &missing[..missing.len().min(10)]);
    // every referenced entity is a mesh or spline (splines are Shapes too)
    let kinds = all.iter().fold([0usize; 3], |mut k, i| {
        match m.shape_entity(i.shape_id).unwrap() {
            e if e.as_mesh().is_some() => k[0] += 1,
            e if e.as_spline().is_some() => k[1] += 1,
            _ => k[2] += 1,
        }
        k
    });
    println!("shape instances: meshes {} splines {} other {}", kinds[0], kinds[1], kinds[2]);
    // NavigationMesh nodes resolve too
    for n in m.nodes().iter().filter(|&&n| m.kind(n) == NodeKind::NavigationMesh) {
        let id: u32 = m.attr(*n, "shapeId").unwrap().parse().unwrap();
        assert!(m.shape_entity(id).and_then(|e| e.as_navmesh()).is_some());
    }
    let _ = sf;

    let t = Instant::now();
    let vis = m.render_instances(&ExtractOptions::default());
    let groups = scene::group_by_shape(&vis);
    println!(
        "BENCH render extraction: {} visible renderable instances, {} shapeId groups in {:.1} ms",
        vis.len(),
        groups.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    // material ids resolve
    let unresolved = vis.iter().flat_map(|i| &i.material_ids).filter(|&&id| m.material(id).is_none()).count();
    assert_eq!(unresolved, 0);
    println!("files {} materials {}", m.files().len(), m.materials().len());
    assert_eq!(m.files().len(), 2395);

    // world matrices: full recompute
    let mut best = f64::MAX;
    for _ in 0..5 {
        best = best.min(m.recompute_world_matrices());
    }
    let rebuild = m.rebuild_scenegraph();
    println!("BENCH world matrices ({} nodes): {best:.2} ms; full scenegraph rebuild (parse transforms): {rebuild:.1} ms", m.node_count());
    assert!(best < 50.0, "world matrices took {best} ms");

    // camera persp as in the file
    let cam = m.persp_camera().unwrap();
    assert_eq!(m.node_id_attr(cam), Some(4948));
}

/// GE writes transform values like printf("%g") (6 significant digits): our formatter reproduces every
/// translation/rotation/scale component of mapUS from its parsed f32 value.
#[test]
fn map_us_number_format() {
    let Some(i3d) = common::repo_file("mapUS.i3d") else { return };
    let doc = i3dxml::Document::load(i3d).unwrap();
    let (mut total, mut bad) = (0usize, Vec::new());
    for e in doc.iter() {
        for (k, v) in doc.attrs(e) {
            if matches!(k, "translation" | "rotation" | "scale") {
                for part in v.split_ascii_whitespace() {
                    total += 1;
                    let f: f32 = part.parse().unwrap();
                    let s = scene::math::fmt_g(f);
                    if s != part {
                        bad.push((part.to_string(), s));
                    }
                }
            }
        }
    }
    println!("number format: {total} components, {} differ: {:?}", bad.len(), &bad[..bad.len().min(10)]);
    assert!(bad.is_empty());
}

#[test]
fn map_us_undo_redo_byte_identical() {
    let Some(mut m) = load() else { return };
    let original = m.document().write();
    let sun = m.find_by_name("sun").unwrap();
    let roots = m.roots();
    // the biggest top-level subtree
    let big = *roots.iter().max_by_key(|&&r| m.subtree(r).len()).unwrap();
    let some_shape = *m.nodes().iter().find(|&&n| m.kind(n) == NodeKind::Shape).unwrap();
    println!("big subtree: {} ({} nodes)", m.name(big), m.subtree(big).len());
    let t = Instant::now();
    m.execute(Command::Rename { node: sun, name: "sun2".into() }).unwrap();
    m.execute(Command::SetTransform {
        node: big,
        transform: Transform { translation: Vec3::new(5.0, 0.0, 0.0), ..m.local_transform(big) },
    })
    .unwrap();
    let t_transform = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    m.execute(Command::MoveNode { node: some_shape, new_parent: Some(sun), index: None, keep_world: true }).unwrap();
    let t_small = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let out = m
        .execute(Command::CreateNode { parent: None, index: Some(1), tag: "TransformGroup".into(), attrs: vec![("name".into(), "new".into())] })
        .unwrap();
    m.execute(Command::MoveNode { node: big, new_parent: out.created, index: None, keep_world: false }).unwrap();
    m.execute(Command::DeleteNode { node: out.created.unwrap() }).unwrap();
    let t_struct = t.elapsed().as_secs_f64() * 1e3;
    let changes = m.take_changes();
    println!(
        "BENCH commands on mapUS: rename+transform of big subtree {t_transform:.1} ms, move of one shape {t_small:.1} ms, 3 structural commands on the big subtree {t_struct:.0} ms; removed {} nodes",
        changes.removed.len()
    );
    let edited = m.document().write();
    assert_ne!(edited, original);
    let t = Instant::now();
    while m.undo() {}
    println!("BENCH undo all: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    assert!(m.document().write() == original, "undo not byte-identical");
    while m.redo() {}
    assert!(m.document().write() == edited, "redo not byte-identical");
    while m.undo() {}
    assert!(m.document().write() == original);
    assert!(!m.is_modified());
}

#[test]
fn map_us_save_identity() {
    let Some(i3d) = common::repo_file("mapUS.i3d") else { return };
    common::repo_file("mapUS.i3d.shapes").unwrap();
    let dir = common::scratch("map_us_save");
    let original = std::fs::read(&i3d).unwrap();
    let shapes_orig = std::fs::read(i3d.with_extension("i3d.shapes")).unwrap();
    let mut m = MapDocument::open_with(&i3d, OpenOptions::default()).unwrap();

    // 1) unchanged save-as -> i3d byte-identical, shapes copied byte-identical
    let out = dir.join("a/mapUS.i3d");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let t = Instant::now();
    let rep = m.save(&out).unwrap();
    println!("BENCH save (i3d + shapes copy): {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    assert!(std::fs::read(&out).unwrap() == original, "unchanged save not byte-identical");
    assert!(!rep.shapes_encoded);
    assert!(std::fs::read(rep.shapes.unwrap()).unwrap() == shapes_orig);

    // 2) save with persp update -> only the persp line differs
    let out2 = dir.join("b/mapUS.i3d");
    std::fs::create_dir_all(out2.parent().unwrap()).unwrap();
    let rep = m
        .save_with(&out2, &SaveOptions { persp: Some((Vec3::new(100.0, 50.5, -20.25), Vec3::new(-30.0, 45.0, 0.0))), ..Default::default() })
        .unwrap();
    let a = String::from_utf8_lossy(&original).into_owned();
    let saved = std::fs::read(&out2).unwrap();
    let b = String::from_utf8_lossy(&saved).into_owned();
    let diff: Vec<(&str, &str)> = a.lines().zip(b.lines()).filter(|(x, y)| x != y).collect();
    assert_eq!(a.lines().count(), b.lines().count());
    assert_eq!(diff.len(), 1, "{diff:?}");
    assert!(diff[0].1.contains(r#"<Camera name="persp" translation="100 50.5 -20.25" rotation="-30 45 0" visibility="false" nodeId="4948""#), "{}", diff[0].1);
    assert!(rep.shapes.is_some());

    // 3) modified shapes are re-encoded (same seed -> byte-identical when the data is unchanged)
    let _ = m.shapes_mut();
    let out3 = dir.join("c/mapUS.i3d");
    std::fs::create_dir_all(out3.parent().unwrap()).unwrap();
    let rep = m.save(&out3).unwrap();
    assert!(rep.shapes_encoded);
    assert!(std::fs::read(rep.shapes.unwrap()).unwrap() == shapes_orig);
    assert!(!m.is_modified());

    // 4) default config: the basegame map path is protected. Only the pure check is used here on purpose
    //    (never call save() with a real basegame path); save() refusal is tested with a fake game dir in model.rs.
    let target = m.path_config().resolve(std::path::Path::new("."), "$data/maps/mapUS/mapUS.i3d");
    assert!(m.path_config().is_protected(&target));
}

/// Gizmo-Drag der größten Gruppe: Kosten pro Frame (SetTransforms in offener Transaktion + Änderungsliste).
#[test]
fn map_us_gizmo_drag_largest_group_per_frame() {
    let Some(mut m) = load() else { return };
    let big = m.nodes().iter().copied().filter(|&n| m.parent(n).is_some()).max_by_key(|&n| m.subtree(n).len()).unwrap();
    let size = m.subtree(big).len();
    let start = m.local_transform(big);
    let original = m.document().write();
    m.begin_transaction("Transform");
    let frames = 60;
    let t = Instant::now();
    for i in 1..=frames {
        let mut tr = start;
        tr.translation += Vec3::new(i as f32 * 0.1, 0.0, 0.0);
        m.execute(Command::SetTransforms { nodes: vec![(big, tr)] }).unwrap();
        let c = m.take_changes();
        assert_eq!(c.transforms_changed.len(), size);
    }
    let per_frame = t.elapsed().as_secs_f64() * 1e3 / frames as f64;
    println!("BENCH gizmo drag '{}' ({size} Nodes): {per_frame:.2} ms/Frame", m.name(big));
    assert_eq!(m.transaction_len(), Some(1));
    m.cancel_transaction();
    assert_eq!(m.document().write(), original);
    assert!(per_frame < 16.0, "{per_frame:.2} ms/Frame");
}
