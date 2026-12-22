//! Random structural edits. In debug builds the document compares its incrementally updated scenegraph with a full
//! rebuild after every edit.

use scene::{glam::Mat4, Command, MapDocument, NewNode, NewParent, PathConfig, PlacedCopies, UserAttrEdit};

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
        match rnd(11) {
            0 | 1 if nodes.len() < 400 => {
                let clip = map.copy_subtrees(&picked).unwrap();
                let targets: Vec<_> = picked.iter().map(|&n| if rnd(2) == 0 { (map.parent(n), Some(n)) } else { (target, None) }).collect();
                map.insert_copies("copy", &clip, &targets).unwrap();
            }
            2 => drop(map.execute(Command::DeleteNodes { nodes: picked })),
            3 | 4 => drop(map.move_scene_nodes(&picked, target, None)), // cycles are refused
            5 => drop(map.undo()),
            6 if nodes.len() < 400 => {
                let after = rnd(2) == 0;
                let copies: Vec<_> = picked
                    .iter()
                    .map(|&n| {
                        let (parent, after) = if after { (map.parent(n), Some(n)) } else { (target, None) };
                        PlacedCopies { source: n, parent, after, matrices: vec![Mat4::from_translation([1.0, 2.0, 3.0].into()); 1 + rnd(3)] }
                    })
                    .collect();
                let created = map.insert_placed("placed", &copies).unwrap();
                assert!(created.iter().flatten().all(|&n| map.world_matrix(n).unwrap().w_axis.truncate().distance([1.0, 2.0, 3.0].into()) < 1e-3));
            }
            7 => {
                let node = |parent| NewNode { parent, tag: "TransformGroup".into(), attrs: vec![("name".into(), "new".into())] };
                let new = map.create_nodes("new", &[node(NewParent::Node(target)), node(NewParent::Created(0)), node(NewParent::Node(None))]).unwrap();
                assert_eq!((map.parent(new[0]), map.parent(new[1])), (target, Some(new[0])));
            }
            8 => drop(map.reparent_nodes("move", &picked.iter().map(|&n| (n, target)).collect::<Vec<_>>())), // cycles are refused
            9 => {
                let name = format!("a{}", rnd(3));
                let set = rnd(3) > 0;
                let has = |map: &MapDocument, n| map.user_attributes(n).iter().any(|a| a.name == name);
                let edits: Vec<_> = picked
                    .iter()
                    .filter(|&&n| set || has(&map, n))
                    .map(|&node| UserAttrEdit { node, name: name.clone(), value: set.then(|| ("string".into(), "x".into())) })
                    .collect();
                map.edit_user_attributes("attribute", &edits).unwrap();
                assert!(edits.iter().all(|e| has(&map, e.node) == set));
            }
            _ => drop(map.redo()),
        }
    }
    while map.undo() {}
    assert!(map.document().write() == before, "undo is not exact");
}
