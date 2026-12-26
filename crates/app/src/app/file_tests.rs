use super::*;
use crate::references::tests::temp_dir;
use scene::{Command as Edit, InsertKind, Primitive};
use std::fs;
use std::io::Write;

#[test]
fn selection_files_and_reference_roundtrip() {
    let dir = temp_dir("selection_files");
    let source = dir.join("source.i3d");
    let mut map = crate::loader::new_map(Default::default()).map;
    let group = map.insert_object(InsertKind::TransformGroup).unwrap();
    let cube = map.insert_object(InsertKind::Primitive(Primitive::Cube)).unwrap();
    map.move_scene_nodes(&[cube], Some(group), None).unwrap();
    map.execute(Edit::SetAttribute {
        node: group,
        name: "translation".into(),
        value: Some("2 3 4".into()),
    })
    .unwrap();
    map.execute(Edit::SetAttribute {
        node: cube,
        name: "materialIds".into(),
        value: Some("1,1".into()),
    })
    .unwrap();
    map.set_user_attribute(cube, "test", "string", "abc").unwrap();
    map.execute(Edit::SetMaterialTexture {
        material: map.materials()[0].node,
        slot: "Texture".into(),
        filename: Some("wood.png".into()),
    })
    .unwrap();
    fs::write(dir.join("wood.dds"), b"texture").unwrap();
    map.save(&source).unwrap();
    let original = fs::read(dir.join("source.i3d.shapes")).unwrap();
    map.insert_object(InsertKind::Primitive(Primitive::Plane)).unwrap();
    map.save(dir.join("renamed.i3d")).unwrap();
    assert_eq!(map.shapes_file_ref().as_deref(), Some("renamed.i3d.shapes"));
    assert_eq!(fs::read(dir.join("source.i3d.shapes")).unwrap(), original);
    let mut dst = crate::loader::new_map(Default::default()).map;
    dst.insert_object(InsertKind::Primitive(Primitive::Plane)).unwrap();
    let imported = dst.import_i3d(&source, false).unwrap()[0];
    let child = dst.children(imported)[0];
    assert_eq!(dst.user_attributes(child).len(), 1);
    assert_eq!(dst.materials().len(), 2);
    assert_eq!(dst.attr(child, "materialIds").as_deref(), Some("2,2"));
    assert_eq!(dst.attr(child, "shapeId").as_deref(), Some("2"));
    assert!(dst.undo());
    assert_eq!(dst.node_count(), 1);
    assert!(dst.files().is_empty());
    assert!(dst.redo());
    dst.selection.set([child]);
    let target = dir.join("out.i3d");
    export::selection(&dst, &target, true).unwrap();
    let copy = MapDocument::open(&target).unwrap();
    assert_eq!(copy.node_count(), 1);
    assert_eq!(copy.local_transform(copy.roots()[0]).translation.to_array(), [2., 3., 4.]);
    assert_eq!(copy.materials().len(), 1);
    assert_eq!(fs::read(&copy.files()[0].path).unwrap(), b"texture");
    assert_eq!(copy.shapes().unwrap().entities.len(), 1);
    let r = dst.import_i3d(&source, true).unwrap()[0];
    assert_eq!(dst.subtree(r), &[r]);
    assert_eq!(dst.reference_file(r).unwrap().path, source);
    let data = crate::references::load_ref_file(&source, dst.path_config()).unwrap();
    assert_eq!(data.tree[1].depth, 1);
    assert!(dst.execute(Edit::Rename { node: r, name: "no".into() }).is_err());
    assert!(dst.set_user_attribute(r, "no", "string", "test").is_err());
    assert!(dst
        .execute(Edit::MoveNode {
            node: child,
            new_parent: Some(r),
            index: None,
            keep_world: true
        })
        .is_err());
    assert!(dst.move_scene_nodes(&[child], Some(r), None).is_err());
    dst.execute(Edit::SetTransform {
        node: r,
        transform: Default::default(),
    })
    .unwrap();
    let bundled = dir.join("ref.i3d");
    export::selection(&dst, &bundled, true).unwrap();
    let copy = MapDocument::open(&bundled).unwrap();
    let nested = MapDocument::open(&copy.files()[0].path).unwrap();
    assert_eq!(fs::read(&nested.files()[0].path).unwrap(), b"texture");
    for ext in ["obj", "fbx"] {
        let path = dir.join(format!("cube.{ext}"));
        export::selection(&dst, &path, false).unwrap();
        if ext == "obj" {
            assert_eq!(fs::read_to_string(path).unwrap().lines().filter(|s| s.starts_with("f ")).count(), 12)
        } else {
            assert!(fs::read(path).unwrap().starts_with(b"Kaydara FBX Binary"))
        }
    }
    println!("Export test {}", dir.display());
}

#[test]
fn mod_archive_and_descriptor() {
    let dir = temp_dir("mod_project");
    let path = dir.join("farm.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for (name, data) in [("farm/modDesc.xml", "<modDesc/>"), ("farm/models/house.i3d", "<i3D><Scene/></i3D>")] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let chosen = mod_project::choose(&path, &Default::default()).unwrap().unwrap();
    let desc = mod_project::descriptor(&chosen).unwrap();
    assert_eq!(mod_project::choose(&desc, &Default::default()).unwrap(), Some(chosen.clone()));
    assert_ne!(mod_project::choose(&path, &Default::default()).unwrap(), Some(chosen));
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file("../escape", zip::write::SimpleFileOptions::default()).unwrap();
    zip.finish().unwrap();
    assert!(mod_project::choose(&path, &Default::default()).is_err());
    assert!(!dir.join("escape").exists());
}

#[test]
fn imported_terrain_survives_resource_remapping() {
    let dir = temp_dir("import-terrain");
    let source = dir.join("terrain.i3d");
    terrain::png_io::save_heightmap(dir.join("dem.png"), &terrain::grid::Grid::filled(65, 65, 1234u16)).unwrap();
    fs::write(
        &source,
        r#"<i3D>
      <Files><File fileId="7" filename="dem.png"/></Files>
      <Materials><Material name="ground" materialId="42"/></Materials>
      <Scene><TerrainTransformGroup name="terrain" nodeId="3" heightMapId="7" materialId="42" unitsPerPixel="2">
        <Layers><DetailLayer name="fill" materialId="42"/></Layers>
      </TerrainTransformGroup></Scene></i3D>"#,
    )
    .unwrap();
    let mut dst = crate::loader::new_map(Default::default());
    dst.map.insert_object(InsertKind::Primitive(Primitive::Cube)).unwrap();
    dst.map.import_i3d(&source, false).unwrap();
    let changes = dst.map.take_changes();
    let update = dst.sync.apply_changes(&dst.map, &changes);
    assert!(update.rebuild && update.terrain_replaced);
    assert!(update.terrain.is_some(), "Terrain-Upload beim Import fehlt");
    let node = dst.map.terrain_node().unwrap();
    assert_eq!(dst.map.attr(node, "materialId").as_deref(), Some("2"));
    assert_eq!(dst.map.material(2).unwrap().name, "ground");
    let terrain = crate::loader::load_terrain(&dst.map).unwrap().unwrap();
    assert_eq!(terrain.heights.read().unwrap().data[0], 1234);
    assert_eq!(terrain.units_per_pixel, 2.);
    dst.map.attach_shared_heightmap(terrain.heights.clone());
    dst.map.edit_heights("Anheben", [0, 0, 1, 1], |grid, _| grid.data[0] = 4321).unwrap();
    dst.map.execute(Edit::DeleteNode { node }).unwrap();
    assert!(dst.map.heightmap().is_none());
    assert!(dst.map.undo());
    assert_eq!(
        crate::loader::load_terrain(&dst.map).unwrap().unwrap().heights.read().unwrap().data[0],
        4321
    );
    assert!(dst.map.undo());
    let mut sync = RenderSync::extract(&dst.map, &dst.table);
    assert!(dst.map.undo());
    let changes = dst.map.take_changes();
    let update = sync.apply_changes(&dst.map, &changes);
    assert!(update.terrain_replaced && update.terrain.is_none());
    assert!(dst.map.redo());
    assert!(crate::loader::load_terrain(&dst.map).unwrap().is_some());
}

#[test]
#[ignore = "Lokale FS25-Installation und vollständige Referenzmap erforderlich"]
fn map_us_import_terrain() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
    let mut dst = crate::loader::new_map(Default::default());
    dst.map.import_i3d(&source, false).unwrap();
    let node = dst.map.terrain_node().unwrap();
    let id = dst.map.attr(node, "materialId").unwrap().parse().unwrap();
    assert_eq!(dst.map.material(id).unwrap().name, "terrainMaterial_mat");
    let layers = dst.map.terrain_layers().unwrap();
    assert!(!layers.layers.is_empty());
    assert!(layers.layers.iter().all(|l| l.unresolved.is_empty()));
    let data = crate::loader::load_terrain(&dst.map).unwrap().unwrap();
    assert_eq!((data.width, data.height), (2049, 2049));
}

/// Scheitert nach der i3d eine XML, erfährt der Nutzer es, und die Map bleibt ungespeichert.
#[test]
fn a_failed_xml_keeps_the_map_unsaved() {
    let dir = temp_dir("failed_xml");
    let desc = dir.join("modDesc.xml");
    fs::write(&desc, "<modDesc>\n    <author>A</author>\n</modDesc>\n").unwrap();
    let mut map = crate::loader::new_map(Default::default()).map;
    let file = dir.join("map.i3d");
    map.save(&file).unwrap();
    let mut map = MapDocument::open(&file).unwrap();
    map.load_map_files();
    map.edit_mod_desc("Author", None, |d| scene::mod_data::set_child_text(d, d.root(), "author", "B")).unwrap();
    let foreign = "<modDesc>\n    <author>C</author>\n</modDesc>\n";
    fs::write(&desc, foreign).unwrap();
    let persp = Default::default();
    let mut fields = Default::default();
    let save = |map: &mut MapDocument, fields: &mut _| save_map(map, &file, persp).and_then(|msg| save_xmls(map, fields, msg));
    assert!(save(&mut map, &mut fields).unwrap_err().to_string().contains("modDesc.xml"));
    assert!(map.is_modified() && map.xml_conflicts() == [desc.clone()]);
    assert_eq!(fs::read_to_string(&desc).unwrap(), foreign);
    map.resolve_xml_conflict(&desc, false).unwrap();
    assert!(save(&mut map, &mut fields).unwrap().contains("modDesc.xml"));
    assert!(!map.is_modified());
    assert!(fs::read_to_string(&desc).unwrap().contains("<author>B</author>"));
}
