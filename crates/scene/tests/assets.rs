//! Assets einfügen, in die Map übernehmen und als Prefab speichern.

use std::path::{Path, PathBuf};

use scene::glam::Vec3;
use scene::{MapDocument, PathConfig};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("scene-assets-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn paths(&self) -> PathConfig {
        PathConfig::with_game_dir(self.0.join("game"))
    }

    fn map(&self) -> MapDocument {
        let path = self.write("mod/maps/map.i3d", r#"<i3D name="map" version="1.6"><Files></Files><Materials></Materials><Scene><TransformGroup name="root" translation="100 0 0" nodeId="1"><TransformGroup name="post" translation="5 2 3" nodeId="2"/></TransformGroup></Scene></i3D>"#);
        MapDocument::open_with(path, scene::OpenOptions { paths: self.paths(), load_shapes: true }).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn i3d(texture: &str, nodes: &str) -> String {
    format!(
        r#"<i3D name="a" version="1.6"><Files><File fileId="7" filename="{texture}"/></Files><Materials><Material name="m" materialId="3"><Texture fileId="7"/></Material></Materials><Scene>{nodes}</Scene></i3D>"#
    )
}

fn position(map: &MapDocument, name: &str) -> Vec3 {
    map.world_matrix(map.find_by_name(name).unwrap()).unwrap().w_axis.truncate()
}

fn names(map: &MapDocument) -> Vec<String> {
    map.files().iter().map(|f| f.filename.clone()).collect()
}

const POINT: Vec3 = Vec3::new(10.0, 20.0, 30.0);
const TWO: &str = r#"<TransformGroup name="a" translation="1 0 0" nodeId="1"/><TransformGroup name="b" translation="3 0 0" nodeId="2"/>"#;

#[test]
fn basegame_assets_are_referenced_in_one_undo_step() {
    let t = Temp::new("basegame");
    let file = t.write("game/data/placeables/bench.i3d", &i3d("bench.png", r#"<TransformGroup name="x" nodeId="1"/>"#));
    let mut map = t.map();
    let before = map.document().to_bytes().unwrap();
    let nodes = map.insert_asset(&file, None, true, POINT).unwrap();
    assert_eq!(map.tag(nodes[0]), "ReferenceNode");
    assert_eq!(map.selection.nodes(), nodes);
    assert_eq!(position(&map, "bench"), POINT);
    assert_eq!(names(&map), ["$data/placeables/bench.i3d"]);
    assert!(map.undo() && !map.can_undo());
    assert_eq!(map.document().to_bytes().unwrap(), before);
}

#[test]
fn a_single_node_of_a_collection_lands_at_the_point() {
    let t = Temp::new("node");
    let file = t.write(
        "game/data/foliage/bushes.i3d",
        r#"<i3D name="a"><Scene><TransformGroup name="g0" nodeId="1"/><TransformGroup name="bush" translation="50 0 0" nodeId="2"><TransformGroup name="LOD0" translation="0 0 4" nodeId="3"/></TransformGroup></Scene></i3D>"#,
    );
    let mut map = t.map();
    let nodes = map.insert_asset(&file, Some("1|0"), true, POINT).unwrap();
    assert_eq!((nodes.len(), map.name(nodes[0]).as_str()), (1, "bush"));
    assert_eq!(position(&map, "bush"), POINT);
    assert!(map.insert_asset(&file, Some("7|0"), true, POINT).is_err());
}

#[test]
fn several_roots_keep_their_arrangement() {
    let t = Temp::new("roots");
    let file = t.write("mod/prefabs/two.i3d", &i3d("$data/x.png", TWO));
    let mut map = t.map();
    map.insert_asset(&file, None, false, POINT).unwrap();
    assert_eq!(position(&map, "a"), POINT + Vec3::X);
    assert_eq!(position(&map, "b"), POINT + Vec3::X * 3.0);
}

/// Dateien aus einem anderen Ordner des Mods bleiben relativ, auch wenn die Map in `maps/` liegt.
#[test]
fn mod_files_outside_the_map_folder_stay_relative() {
    let t = Temp::new("relative");
    t.write("mod/modDesc.xml", "<modDesc/>");
    let file = t.write("mod/placeables/shed.i3d", &i3d("../textures/shed.png", r#"<TransformGroup name="x" nodeId="1"/>"#));
    let mut map = t.map();
    map.insert_asset(&file, None, true, POINT).unwrap();
    assert_eq!(names(&map), ["../placeables/shed.i3d"]);
    assert_eq!(scene::asset_catalog::project_dir(map.path().unwrap()), Some(t.0.join("mod")));
}

#[test]
fn library_assets_are_copied_next_to_the_map_with_everything_they_need() {
    let t = Temp::new("library");
    let file = t.write("library/deco/lamp/lamp.i3d", &i3d("../../textures/metal.png", r#"<TransformGroup name="x" nodeId="1"/>"#));
    t.write("library/textures/metal.dds", "metal");
    let mut map = t.map();
    map.insert_asset(&file, None, true, POINT).unwrap();
    assert_eq!(names(&map), ["assets/lamp/lamp.i3d"]);
    let copy = t.0.join("mod/maps/assets/lamp");
    assert_eq!(std::fs::read(copy.join("files/metal.dds")).unwrap(), b"metal");
    let installed = MapDocument::open_with(copy.join("lamp.i3d"), scene::OpenOptions { paths: t.paths(), load_shapes: true }).unwrap();
    assert_eq!(names(&installed), ["files/metal.dds"]);

    // Gleicher Inhalt wird weiterverwendet, geänderter überschreibt nichts.
    map.insert_asset(&file, None, true, POINT).unwrap();
    assert!(!t.0.join("mod/maps/assets/lamp_2").exists());
    t.write("library/textures/metal.dds", "METAL");
    map.insert_asset(&file, None, true, POINT).unwrap();
    assert_eq!(std::fs::read(copy.join("files/metal.dds")).unwrap(), b"metal");
    assert_eq!(names(&map).last().unwrap(), "assets/lamp_2/lamp.i3d");
}

#[test]
fn embedded_library_assets_leave_only_their_textures() {
    let t = Temp::new("embedded");
    let file = t.write("library/lamp.i3d", &i3d("metal.png", r#"<TransformGroup name="lamp" materialIds="3" nodeId="1"/>"#));
    t.write("library/metal.png", "metal");
    let mut map = t.map();
    map.insert_asset(&file, None, false, POINT).unwrap();
    assert_eq!(position(&map, "lamp"), POINT);
    assert_eq!(names(&map), ["assets/lamp/metal.png"]);
    assert!(t.0.join("mod/maps/assets/lamp/metal.png").is_file());
    assert!(!t.0.join("mod/maps/assets/lamp/lamp.i3d").exists());
    assert!(file.is_file(), "die Vorlage bleibt");
}

#[test]
fn unsaved_maps_only_take_basegame_assets() {
    let t = Temp::new("unsaved");
    let file = t.write("library/lamp.i3d", &i3d("$data/x.png", TWO));
    let xml = i3dxml::Document::parse(r#"<i3D name="n"><Files></Files><Scene></Scene></i3D>"#).unwrap();
    let mut map = MapDocument::from_document(xml, None, t.paths());
    assert!(map.insert_asset(&file, None, true, POINT).unwrap_err().to_string().contains("speichern"));
    let bench = t.write("game/data/bench.i3d", &i3d("bench.png", r#"<TransformGroup name="bench" materialIds="3" nodeId="1"/>"#));
    map.insert_asset(&bench, None, false, POINT).unwrap();
    assert_eq!(names(&map), ["$data/bench.png"], "relative Texturen des Basegames");
}

fn save(map: &MapDocument, name: &str, file: &Path) -> PathBuf {
    map.save_asset(&[map.find_by_name(name).unwrap()], file).unwrap()
}

#[test]
fn saved_assets_are_centered_and_self_contained() {
    let t = Temp::new("save");
    t.write("mod/maps/wood.png", "wood");
    let map_file = t.write(
        "mod/maps/map.i3d",
        &i3d("wood.png", r#"<TransformGroup name="root" translation="100 0 0" nodeId="1"><TransformGroup name="post" materialIds="3" translation="5 2 3" nodeId="2"/></TransformGroup>"#),
    );
    let map = MapDocument::open_with(&map_file, scene::OpenOptions { paths: t.paths(), load_shapes: true }).unwrap();
    let open = |p: &Path| MapDocument::open_with(p, scene::OpenOptions { paths: t.paths(), load_shapes: true }).unwrap();

    let prefab = open(&save(&map, "post", &t.0.join("mod/maps/prefabs/post.i3d")));
    assert_eq!(position(&prefab, "post"), Vec3::ZERO);
    assert_eq!(names(&prefab), ["../wood.png"], "Prefabs im Mod teilen sich die Texturen");

    let file = save(&map, "post", &t.0.join("library/Holz/post.i3d"));
    assert_eq!(file, t.0.join("library/Holz/post/post.i3d"));
    let asset = open(&file);
    assert_eq!(names(&asset), ["files/wood.png"]);
    assert!(file.with_file_name("files").join("wood.png").is_file());

    assert!(map.save_asset(&[map.find_by_name("post").unwrap()], &map_file).is_err(), "nie die offene Map überschreiben");
    assert!(map.save_asset(&[map.find_by_name("post").unwrap()], &t.0.join("game/data/x.i3d")).is_err(), "Basegame gesperrt");
    assert!(map.save_asset(&[], &t.0.join("library/leer.i3d")).is_err());
}

/// Echtes Basegame: alle Büsche und eine Stichprobe der übrigen Assets lassen sich in beiden Arten einfügen.
#[test]
#[ignore = "braucht das Basegame"]
fn basegame_assets_can_be_inserted() {
    let paths = PathConfig::default();
    let list = scene::asset_catalog::basegame(&paths);
    let mut failed = Vec::new();
    let mut count = 0;
    for (i, a) in list.iter().enumerate().filter(|(i, a)| a.node.is_some() || i % 25 == 0) {
        let xml = i3dxml::Document::parse(r#"<i3D name="n"><Files></Files><Materials></Materials><Scene></Scene></i3D>"#).unwrap();
        let mut map = MapDocument::from_document(xml, None, paths.clone());
        for reference in [true, false] {
            count += 1;
            match map.insert_asset(&a.file, a.node.as_deref(), reference, POINT) {
                Ok(nodes) if a.node.is_some() => {
                    assert_eq!(map.world_matrix(nodes[0]).unwrap().w_axis.truncate(), POINT);
                    assert!(!map.name(nodes[0]).starts_with("LOD"), "{}", a.id());
                }
                Ok(_) => {}
                Err(e) => failed.push(format!("{i} {} {reference}: {e}", a.id())),
            }
        }
        assert!(map.files().iter().all(|f| f.filename.starts_with("$data/")), "{}: {:?}", a.id(), names(&map));
    }
    assert!(failed.is_empty(), "{} von {count}: {failed:#?}", failed.len());
}
