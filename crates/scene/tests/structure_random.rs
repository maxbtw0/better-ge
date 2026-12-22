//! Random structural edits. In debug builds the document compares its incrementally updated scenegraph with a full
//! rebuild after every edit.

use scene::{Command, MapDocument, PathConfig};

fn map() -> MapDocument {
    let mut nodes = String::new();
    let mut id = 1;
    for g in 0..6 {
        nodes += &format!("<TransformGroup name=\"g{g}\" translation=\"{g} 0 0\" nodeId=\"{id}\">");
        id += 1;
        for s in 0..4 {
            nodes += &format!("<TransformGroup name=\"s{s}\" translation=\"0 {s} 0\" nodeId=\"{id}\"><Dummy name=\"d\" nodeId=\"{}\"/></TransformGroup>", id + 1);
            id += 2;
        }
        nodes += "</TransformGroup>";
    }
    let xml = format!("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><i3D name=\"t\"><Files/><Materials/><Scene>{nodes}</Scene><UserAttributes/></i3D>");
    MapDocument::from_document(i3dxml::Document::parse(&xml).unwrap(), None, PathConfig::default())
}

#[test]
fn random_edits_keep_the_graph_and_undo_exact() {
    for seed in 1..60 {
        run(seed);
    }
}

fn run(mut seed: u32) {
    let mut rnd = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    let mut map = map();
    map.set_undo_steps(256);
    let before = map.document().write();
    for _ in 0..200 {
        let nodes = map.nodes().to_vec();
        if nodes.len() < 4 {
            map.undo();
            continue;
        }
        let picked: Vec<_> = (0..1 + rnd(4)).map(|_| nodes[rnd(nodes.len())]).collect();
        let picked = map.top_level(&picked);
        let target = (rnd(5) > 0).then(|| nodes[rnd(nodes.len())]);
        match rnd(7) {
            0 | 1 if nodes.len() < 400 => {
                let clip = map.copy_subtrees(&picked).unwrap();
                let targets: Vec<_> = picked.iter().map(|&n| if rnd(2) == 0 { (map.parent(n), Some(n)) } else { (target, None) }).collect();
                map.insert_series("copy", &clip, &targets, 1 + rnd(3)).unwrap();
            }
            2 => drop(map.execute(Command::DeleteNodes { nodes: picked })),
            3 | 4 => drop(map.move_scene_nodes(&picked, target, None)), // cycles are refused
            5 => drop(map.undo()),
            _ => drop(map.redo()),
        }
    }
    while map.undo() {}
    assert!(map.document().write() == before, "undo is not exact");
}
