//! Vergleich mit Navigationsmeshes, die der GIANTS Editor 10.0.14 aus denselben Dreiecken erzeugt hat.
//! Daten: `research/navmesh/make_scene.py` + `run_ge.py`. Name im Shapes-File: `szene__parameter`.

use navmesh::{build, Error, Params};
use std::path::Path;

fn params(key: &str) -> Params {
    let mut p = Params {
        cell_size: 0.15,
        cell_height: 0.2,
        agent_height: 2.0,
        agent_radius: 0.5,
        agent_max_climb: 0.4,
        agent_max_slope: 45.0,
        min_region_size: 8.0,
        merge_region_size: 20.0,
        max_edge_length: 12.0,
        max_edge_error: 1.3,
    };
    match key {
        "p0" => {}
        "cs3" => p.cell_size = 0.3,
        "ch1" => p.cell_height = 0.1,
        "h1" => p.agent_height = 1.05,
        "r0" => p.agent_radius = 0.0,
        "r1" => p.agent_radius = 1.0,
        "c9" => p.agent_max_climb = 0.9,
        "sl20" => p.agent_max_slope = 20.0,
        "min0" => p.min_region_size = 0.0,
        "min30" => p.min_region_size = 30.0,
        "mrg0" => p.merge_region_size = 0.0,
        "mrg60" => p.merge_region_size = 60.0,
        "e0" => p.max_edge_length = 0.0,
        "e2" => p.max_edge_length = 2.0,
        "e40" => p.max_edge_length = 40.0,
        "s0" => p.max_edge_error = 0.1,
        "s3" => p.max_edge_error = 3.0,
        _ => panic!("unbekannter Parametersatz {key}"),
    }
    p
}

/// (gleich, gesamt, Abweichungen)
fn compare(path: &Path) -> (usize, usize, Vec<String>) {
    let file = shapes::ShapesFile::load(path).expect("Shapes lesen");
    let (mut same, mut total, mut diff) = (0, 0, Vec::new());
    for ge in file.navmeshes() {
        let (scene, key) = ge.name.split_once("__").expect("Name szene__parameter");
        let mesh = file.meshes().find(|m| m.name == scene).expect("Quellmesh");
        let idx = mesh.absolute_indices();
        let tris: Vec<[u32; 3]> = idx.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
        total += 1;
        let ours = match build(&mesh.positions, &tris, &params(key)) {
            Ok(n) => n,
            Err(Error::Empty) if ge.polys.is_empty() => {
                same += 1;
                continue;
            }
            Err(e) => {
                diff.push(format!("{}: {e}, GE {} Polygone", ge.name, ge.polys.len()));
                continue;
            }
        };
        let polys = ours.polys.len() == ge.polys.len()
            && ours.polys.iter().zip(&ge.polys).all(|(a, b)| a.vertices == b.vertices && a.neighbours == b.neighbours);
        if polys && ours.vertices == ge.vertices && ours.bb_min == ge.bb_min && ours.bb_max == ge.bb_max {
            same += 1;
        } else {
            let off = ours.vertices.iter().zip(&ge.vertices).flat_map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs())).fold(0.0, f32::max);
            diff.push(format!(
                "{}: {} Ecken/{} Polygone, GE {}/{}, Abstand {off}, Polygone gleich {polys}",
                ge.name,
                ours.vertices.len(),
                ours.polys.len(),
                ge.vertices.len(),
                ge.polys.len()
            ));
        }
    }
    (same, total, diff)
}

#[test]
fn matches_the_ge() {
    let (_, total, diff) = compare(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ge_10_0_14.i3d.shapes"));
    assert_eq!((total, diff), (52, Vec::new()));
}

#[test]
fn invalid_input_is_reported() {
    let (v, t) = ([[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 0.0]], [[0, 1, 2]]);
    let p = Params::default();
    assert_eq!(build(&v, &[], &p), Err(Error::NoTriangles));
    assert_eq!(build(&v, &t, &Params { cell_size: 0.0, ..p }), Err(Error::InvalidParameter("Cell size")));
    assert_eq!(build(&v, &t, &Params { min_region_size: 1000.0, ..p }), Err(Error::Empty));
    assert!(matches!(build(&v, &t, &Params { cell_size: 0.001, ..p }), Err(Error::GridTooLarge { .. })));
    // Fläche kleiner als eine Zelle, senkrecht oder zu einem Punkt zusammengefallen
    assert_eq!(build(&v.map(|p| p.map(|c| c * 0.001)), &t, &p), Err(Error::Empty));
    assert_eq!(build(&[[1.0; 3]; 3], &t, &p), Err(Error::Empty));
}

/// Voller Satz aus `tests/T26_navmesh/` (nicht im Repo).
#[test]
#[ignore]
fn full_ge_sweep() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/T26_navmesh/full/nav.i3d.shapes");
    let (same, total, diff) = compare(&path);
    println!("{same}/{total} bitgleich\n{}", diff.join("\n"));
    assert!(diff.is_empty());
}
