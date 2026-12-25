//! Navigationsmeshes aus der Szene gegen den GIANTS Editor 10.0.14, Daten aus `research/navmesh/`.

use scene::navmesh::{Animal, BASEGAME_MASK, Cull, Params, Sources, TerrainSource};
use scene::{MapDocument, NodeId};
use std::path::PathBuf;

fn file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/navmesh").join(name)
}

fn assert_same(ours: &navmesh::NavMesh, ge: &shapes::NavMesh) {
    assert_eq!((ours.bb_min, ours.bb_max), (ge.bb_min, ge.bb_max), "{}: Bereich", ge.name);
    assert_eq!(ours.vertices, ge.vertices, "{}: Ecken", ge.name);
    let polys: Vec<_> = ours.polys.iter().map(|p| (&p.vertices, &p.neighbours)).collect();
    assert_eq!(polys, ge.polys.iter().map(|p| (&p.vertices, &p.neighbours)).collect::<Vec<_>>(), "{}: Polygone", ge.name);
}

/// Masken, Transformationen, unsichtbare, gespiegelte und umgedrehte Objekte.
#[test]
fn objects_match_the_ge() {
    let mut map = MapDocument::open(file("objects.i3d")).unwrap();
    let params = Params { min_region_size: 0.0, max_edge_error: 1.3, ..Params::default() };
    for (name, mask) in [("m1", 1), ("mff", 0xff)] {
        let g = map.navmesh_geometry(&Sources { mask, terrain: None, roots: vec![] }, None).unwrap();
        let ge = map.find_by_name(name).and_then(|n| map.navmesh(n)).unwrap();
        assert_same(&g.build(&params).unwrap(), ge);
    }
    // Der GE sieht nur acht Bits der Maske
    let none = map.navmesh_geometry(&Sources { mask: 0x100, terrain: None, roots: vec![] }, None).unwrap();
    assert!(none.triangles.is_empty() && none.build(&params).is_err());
    // Im lokalen Raum eines Nodes
    let parent = map.find_by_name("p_y5").unwrap();
    let g = map.navmesh_geometry(&Sources { mask: 1, terrain: None, roots: vec![parent] }, Some(parent)).unwrap();
    let ge = map.find_by_name("sub").and_then(|n| map.navmesh(n)).unwrap();
    assert_same(&g.build(&params).unwrap(), ge);
}

#[test]
fn terrain_matches_the_ge() {
    let mut map = MapDocument::open(file("terrain.i3d")).unwrap();
    let ge = shapes::ShapesFile::load(file("terrain_ge.i3d.shapes")).unwrap();
    let cull = |layer: &str, channels| Some(Cull { layer: layer.into(), channels });
    for (name, cull) in [
        ("t1", None),
        ("tcull", cull("infoLayer", 1)),
        ("tcull2", cull("infoLayer", 2)),
        ("tcull3", cull("infoLayer", 3)),
        ("tmissing", cull("gibtEsNicht", 1)),
    ] {
        let sources = Sources { mask: 1, terrain: Some(TerrainSource { step: 1, cull }), roots: vec![] };
        let g = map.navmesh_geometry(&sources, None).unwrap();
        assert_eq!(g.missing_layer.is_some(), name == "tmissing");
        assert_same(&g.build(&Params { max_edge_error: 1.3, ..Params::default() }).unwrap(), ge.navmeshes().find(|n| n.name == name).unwrap());
    }
    // Dreieckszahlen des GE-Dialogs für 12,5 / 25 / 50 / 100 % (plus 12 der Box)
    let mut count = |step| {
        let sources = Sources { mask: 1, terrain: Some(TerrainSource { step, cull: cull("infoLayer", 1) }), roots: vec![] };
        map.navmesh_geometry(&sources, None).unwrap().triangles.len()
    };
    assert_eq!([count(8), count(1)], [24, 612]);
}

#[test]
fn create_update_and_undo() {
    let mut map = MapDocument::open(file("objects.i3d")).unwrap();
    let params = Params { min_region_size: 0.0, ..Params::default() };
    let build = |map: &mut MapDocument, mask, target: Option<NodeId>| {
        map.navmesh_geometry(&Sources { mask, terrain: None, roots: vec![] }, target).unwrap().build(&params).unwrap()
    };
    let one = build(&mut map, 1, None);
    let n = map.set_navmesh(None, "NavMesh", &params, &one).unwrap();
    assert_eq!((map.tag(n), map.name(n).as_str(), map.parent(n)), ("NavigationMesh", "NavMesh", None));
    assert_eq!(map.selection.nodes(), [n]);
    assert_eq!(map.navmesh(n).unwrap().polys.len(), one.polys.len());
    let shape = map.shape_id(n);

    let all = build(&mut map, 0xff, Some(n));
    assert_eq!(map.set_navmesh(Some(n), "egal", &params, &all).unwrap(), n);
    assert_eq!((map.shape_id(n), map.navmesh(n).unwrap().polys.len()), (shape, all.polys.len()));
    assert_eq!(map.navmesh(n).unwrap().name, "NavMesh");
    assert!(map.undo());
    assert_eq!(map.navmesh(n).unwrap().polys.len(), one.polys.len());
    assert!(map.undo());
    assert!(!map.is_node(n));

    // `m100` hat der GE ohne Mesh gespeichert
    let empty = map.find_by_name("m100").unwrap();
    map.set_navmesh(Some(empty), "", &params, &one).unwrap();
    assert!(map.navmesh(empty).is_some());
    let shape = map.find_by_name("mask1").unwrap();
    assert!(map.set_navmesh(Some(shape), "", &params, &one).is_err());
}

/// Die Vorlagen treffen die fertigen Navigationsmeshes des Basegames. Positionen in der XML sind gerundet, daher mit Toleranz.
#[test]
#[ignore = "braucht das Basegame"]
fn animal_presets_rebuild_basegame_barns() {
    let dir = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/placeables/brandless/animalHusbandries";
    for (barn, animal, polys) in [("pigBarn", "PIG", 70), ("chickenCoop01", "CHICKEN", 1), ("chickenCoop02", "CHICKEN", 1), ("chickenCoop03", "CHICKEN", 14)] {
        let mut map = MapDocument::open(format!("{dir}/{barn}/navigationMesh.i3d")).unwrap();
        let params = Animal::find(animal).unwrap().params(Params { min_region_size: 0.0, ..Params::default() });
        let ours = map.navmesh_geometry(&Sources { mask: BASEGAME_MASK, terrain: None, roots: vec![] }, None).unwrap().build(&params).unwrap();
        let ge = map.find_nodes(|n| map.tag(n) == "NavigationMesh")[0];
        let ge = map.navmesh(ge).unwrap();
        assert_eq!((ours.polys.len(), ge.polys.len()), (polys, polys), "{barn}");
        assert!(ours.polys.iter().map(|p| (&p.vertices, &p.neighbours)).eq(ge.polys.iter().map(|p| (&p.vertices, &p.neighbours))), "{barn}: Polygone");
        let near = |a: &[f32; 3], b: &[f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3);
        assert!(ours.vertices.len() == ge.vertices.len() && ours.vertices.iter().zip(&ge.vertices).all(|(a, b)| near(a, b)), "{barn}: Ecken");
    }
}
