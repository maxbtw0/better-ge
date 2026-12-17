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
    assert_eq!(data.tree[1].0, 1);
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
