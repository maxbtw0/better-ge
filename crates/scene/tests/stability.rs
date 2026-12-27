mod common;

use scene::{InsertKind, MapDocument};

#[test]
#[ignore = "requires mapUS and writes a large scratch copy"]
fn edited_map_reopens_with_saved_spline_and_undo_state() {
    let source = common::repo_file("mapUS.i3d").expect("mapUS");
    let dir = common::scratch("stability");
    let file = dir.join("copy.i3d");
    let mut map = MapDocument::open(source).unwrap();
    let count = map.nodes().len();
    let node = map.insert_object(InsertKind::Spline).unwrap();
    let name = map.name(node);
    let id = map.spline(node).unwrap().id;
    let original = map.spline(node).unwrap().points.clone();
    let report = map.save(&file).unwrap();
    assert_eq!(report.shapes.unwrap(), dir.join("copy.i3d.shapes"));
    assert!(!map.is_modified());
    assert!(map.undo() && map.is_modified());
    assert!(map.redo() && !map.is_modified());
    drop(map);
    for step in 1..=3 {
        let mut map = MapDocument::open(&file).unwrap();
        assert_eq!(map.nodes().len(), count + 1);
        let node = map.nodes().iter().copied().find(|&n| map.spline(n).is_some_and(|s| s.id == id)).unwrap();
        assert_eq!(map.name(node), name);
        let mut points = original.clone();
        points[1][1] = (step - 1) as f32;
        assert_eq!(map.spline(node).unwrap().points, points);
        points[1][1] = step as f32;
        map.set_spline_points(node, points).unwrap();
        assert!(map.undo() && !map.is_modified());
        assert!(map.redo() && map.is_modified());
        map.save(&file).unwrap();
        assert!(!map.is_modified());
    }
    let map = MapDocument::open(file).unwrap();
    assert_eq!(map.shape_entity(id).unwrap().as_spline().unwrap().points[1][1], 3.0);
}
