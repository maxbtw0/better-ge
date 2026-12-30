//! Document model on a small hand-written map: scenegraph, transforms, commands, undo/redo, events, save.

mod common;

use glam::{Mat4, Vec3};
use i3dxml::Document;
use scene::{
    Command, ExtractOptions, MapDocument, NodeKind, PathConfig, SaveOptions, SceneError, Transform,
};

const MAP: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>

<i3D name="t.i3d" version="1.6">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>

  <Files>
    <File fileId="1" filename="$data/shared/a_diffuse.png"/>
    <File fileId="2" filename="textures/b_normal.png"/>
    <File fileId="3" filename="trees/tree.i3d"/>
  </Files>


  <Materials>
    <Material name="m1" materialId="4" diffuseColor="0.5 0.25 1 1">
    </Material>
    <Material name="m2" materialId="5">
      <Texture fileId="1"/>
      <Normalmap fileId="2"/>
      <CustomParameter name="p" value="1 2 3 4"/>
    </Material>
  </Materials>


  <Shapes externalShapesFile="t.i3d.shapes">
  </Shapes>

  <Scene>
    <Camera name="persp" translation="-491.341 91.8175 -336.652" rotation="-23.8101 65.4774 1.28564e-06" visibility="false" nodeId="10" fov="60" nearClip="0.01" farClip="6000"/>
    <TerrainTransformGroup name="terrain" nodeId="11" heightMapId="1">
      <Layers>
        <Layer name="l1" detailMapId="1"/>
      </Layers>
    </TerrainTransformGroup>
    <TransformGroup name="g" translation="10 0 0" nodeId="12">
      <Shape name="s1" rotation="0 90 0" shapeId="1" nodeId="13" castsShadows="true" materialIds="4,5"/>
      <TransformGroup name="hidden" visibility="false" nodeId="14">
        <Shape name="s2" translation="0 1 0" shapeId="2" nodeId="15" materialIds="4"/>
      </TransformGroup>
      <Shape name="col" shapeId="1" nodeId="16" nonRenderable="true" materialIds="4"/>
    </TransformGroup>
    <ReferenceNode name="tree" translation="1 2 3" referenceId="3" nodeId="17"/>
  </Scene>

</i3D>
"#;

fn open(src: &str) -> MapDocument {
    let doc = Document::parse(src).unwrap();
    MapDocument::from_document(doc, Some("D:/maps/t/t.i3d".into()), PathConfig::with_game_dir("G:/game"))
}

fn text(m: &MapDocument) -> String {
    m.document().write()
}

fn by_name(m: &MapDocument, n: &str) -> scene::NodeId {
    m.find_by_name(n).unwrap_or_else(|| panic!("node {n}"))
}

#[test]
fn scenegraph_view() {
    let m = open(MAP);
    assert_eq!(m.node_count(), 8);
    let roots: Vec<String> = m.roots().into_iter().map(|n| m.name(n)).collect();
    assert_eq!(roots, ["persp", "terrain", "g", "tree"]);
    // terrain data children are not nodes
    assert!(m.children(by_name(&m, "terrain")).is_empty());
    let g = by_name(&m, "g");
    let kids: Vec<String> = m.children(g).into_iter().map(|n| m.name(n)).collect();
    assert_eq!(kids, ["s1", "hidden", "col"]);
    assert_eq!(m.parent(by_name(&m, "s2")), Some(by_name(&m, "hidden")));
    assert_eq!(m.parent(g), None);
    assert_eq!(m.kind(by_name(&m, "s1")), NodeKind::Shape);
    assert_eq!(m.kind(by_name(&m, "terrain")), NodeKind::TerrainTransformGroup);
    assert_eq!(m.node_id_attr(by_name(&m, "s1")), Some(13));
    assert_eq!(m.find_by_node_id(15), Some(by_name(&m, "s2")));
    assert_eq!(m.subtree(g).len(), 5);
    // reference file resolution
    let r = m.reference_file(by_name(&m, "tree")).unwrap();
    assert_eq!(r.path, std::path::PathBuf::from("D:/maps/t/trees/tree.i3d"));
}

#[test]
fn world_matrices_and_visibility() {
    let m = open(MAP);
    let s1 = by_name(&m, "s1");
    // g translates +10 x, s1 rotates 90 deg about y: local +Z -> world +X direction
    let w = m.world_matrix(s1).unwrap();
    assert!(w.transform_point3(Vec3::ZERO).abs_diff_eq(Vec3::new(10.0, 0.0, 0.0), 1e-5));
    assert!(w.transform_vector3(Vec3::Z).abs_diff_eq(Vec3::X, 1e-5));
    let s2 = by_name(&m, "s2");
    assert!(m.world_matrix(s2).unwrap().transform_point3(Vec3::ZERO).abs_diff_eq(Vec3::new(10.0, 1.0, 0.0), 1e-5));
    assert!(m.is_visible(s1));
    assert!(!m.is_visible(s2), "hidden by parent");
    assert!(m.own_visibility(s2));
    assert!(!m.is_visible(by_name(&m, "persp")));
}

#[test]
fn render_extraction_and_tables() {
    let m = open(MAP);
    let all = m.render_instances(&ExtractOptions::ALL);
    assert_eq!(all.len(), 3);
    let vis = m.render_instances(&ExtractOptions::default());
    assert_eq!(vis.len(), 1, "hidden and nonRenderable skipped");
    assert_eq!(vis[0].shape_id, 1);
    assert_eq!(vis[0].material_ids, [4, 5]);
    assert!(vis[0].casts_shadows);
    let groups = scene::group_by_shape(&all);
    assert_eq!(groups[&1].len(), 2);
    assert_eq!(groups[&2].len(), 1);

    assert_eq!(m.files().len(), 3);
    assert_eq!(m.file(1).unwrap().path, std::path::PathBuf::from("G:/game/data/shared/a_diffuse.png"));
    assert_eq!(m.file(2).unwrap().path, std::path::PathBuf::from("D:/maps/t/textures/b_normal.png"));
    let m1 = m.material(4).unwrap();
    assert_eq!(m1.diffuse_color, Some([0.5, 0.25, 1.0, 1.0]));
    let m2 = m.material(5).unwrap();
    assert_eq!(m2.diffuse_file, Some(1));
    assert_eq!(m2.normal_file, Some(2));
    assert_eq!(m2.custom_parameters, [("p".to_string(), "1 2 3 4".to_string())]);
}

/// Runs `cmds`, then undo -> original bytes, redo -> edited bytes, undo again -> original.
fn check_undo_redo(src: &str, make: impl Fn(&MapDocument) -> Vec<Command>) {
    let mut m = open(src);
    let original = text(&m);
    for c in make(&m) {
        m.execute(c).unwrap();
    }
    let edited = text(&m);
    assert_ne!(edited, original);
    while m.undo() {}
    assert_eq!(text(&m), original, "undo not byte-identical");
    while m.redo() {}
    assert_eq!(text(&m), edited, "redo not byte-identical");
    while m.undo() {}
    assert_eq!(text(&m), original);
    // derived data follows
    let fresh = open(src);
    assert_eq!(m.nodes(), fresh.nodes());
    assert_eq!(m.world_matrices(), fresh.world_matrices());
}

fn all_commands(m: &MapDocument) -> Vec<Command> {
    let g = by_name(m, "g");
    let s1 = by_name(m, "s1");
    let hidden = by_name(m, "hidden");
    vec![
        Command::Rename { node: s1, name: "renamed & <x>".into() },
        Command::SetAttribute { node: s1, name: "clipDistance".into(), value: Some("300".into()) },
        Command::SetAttribute { node: s1, name: "castsShadows".into(), value: None },
        Command::SetTransform {
            node: g,
            transform: Transform { translation: Vec3::new(1.5, 2.0, 0.0), ..Default::default() },
        },
        Command::SetVisibility { node: hidden, visible: true },
        Command::CreateNode {
            parent: Some(hidden),
            index: Some(0),
            tag: "TransformGroup".into(),
            attrs: vec![("name".into(), "new".into()), ("translation".into(), "1 1 1".into())],
        },
        Command::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs: vec![] },
        Command::MoveNode { node: s1, new_parent: Some(hidden), index: None, keep_world: true },
        Command::MoveNode { node: hidden, new_parent: None, index: Some(0), keep_world: false },
        Command::DeleteNode { node: g },
        Command::SetMaterialTexture { material: m.material(4).unwrap().node, slot: "Texture".into(), filename: Some("$data/new_diffuse.png".into()) },
        Command::SetMaterialTexture { material: m.material(5).unwrap().node, slot: "Glossmap".into(), filename: Some("textures/b_normal.png".into()) },
        Command::SetMaterialTexture { material: m.material(5).unwrap().node, slot: "Normalmap".into(), filename: None },
        Command::SetMaterialTexture { material: m.material(5).unwrap().node, slot: "Texture".into(), filename: Some("$data/other.png".into()) },
        Command::SetCustomParameter { material: m.material(4).unwrap().node, name: "tint".into(), value: Some("1 0 0".into()) },
    ]
}

#[test]
fn custom_shader_command() {
    let mut m = open(MAP);
    let original = text(&m);
    let m1 = m.material(4).unwrap().node;
    // neue Datei: <File> mit fileId = max + 1, customShaderId an GE-Position
    m.execute(Command::SetCustomShader { material: m1, filename: Some("$data/shaders/placeableShader.xml".into()) }).unwrap();
    assert_eq!(m.material(4).unwrap().custom_shader_file, Some(4));
    let t = text(&m);
    assert!(t.contains("<File fileId=\"4\" filename=\"$data/shaders/placeableShader.xml\"/>"), "{t}");
    assert!(t.contains("<Material name=\"m1\" materialId=\"4\" diffuseColor=\"0.5 0.25 1 1\" customShaderId=\"4\">"), "{t}");
    // vorhandene Datei wiederverwenden
    let m2 = m.material(5).unwrap().node;
    m.execute(Command::SetCustomShader { material: m2, filename: Some("$data/shaders/placeableShader.xml".into()) }).unwrap();
    assert_eq!(m.material(5).unwrap().custom_shader_file, Some(4));
    assert_eq!(m.files().len(), 4);
    m.execute(Command::SetCustomShader { material: m1, filename: None }).unwrap();
    assert_eq!(m.material(4).unwrap().custom_shader_file, None);
    assert!(m.execute(Command::SetCustomShader { material: m1, filename: None }).is_err());
    assert!(m.execute(Command::SetCustomShader { material: by_name(&m, "g"), filename: Some("x.xml".into()) }).is_err());
    assert_eq!(m.undo_label(), Some("Remove shader"));
    while m.undo() {}
    assert_eq!(text(&m), original, "Undo byte-identisch");
}

#[test]
fn instance_parameter_command() {
    let mut m = open(MAP);
    let original = text(&m);
    let (s1, s2) = (by_name(&m, "s1"), by_name(&m, "s2"));
    assert!(m.instance_parameters(s1).is_empty());
    // Abschnitt wird hinter <Materials> angelegt (Layout wie GE, vgl. mapUS.i3d)
    m.execute(Command::SetInstanceParameter { shape: s2, material_index: 0, name: "yOffset".into(), value: Some("0.5 ".into()) }).unwrap();
    let t = text(&m);
    assert!(
        t.contains("  </Materials>\n\n\n  <PerInstanceMaterialParameters>\n    <PerInstanceMaterialParameter nodeId=\"15\">\n      <CustomParameter materialIndex=\"0\" name=\"yOffset\" value=\"0.5 \"/>\n    </PerInstanceMaterialParameter>\n  </PerInstanceMaterialParameters>\n\n\n  <Shapes"),
        "{t}"
    );
    // zweiter Eintrag nach nodeId sortiert davor, zweiter Parameter dahinter
    m.execute(Command::SetInstanceParameter { shape: s1, material_index: 1, name: "yOffset".into(), value: Some("1 ".into()) }).unwrap();
    m.execute(Command::SetInstanceParameter { shape: s1, material_index: 1, name: "hideSectionStates".into(), value: Some("1 0 1 1 ".into()) }).unwrap();
    let t = text(&m);
    assert!(t.find("PerInstanceMaterialParameter nodeId=\"13\"").unwrap() < t.find("PerInstanceMaterialParameter nodeId=\"15\"").unwrap(), "{t}");
    let p = m.instance_parameters(s1);
    assert_eq!(p.iter().map(|p| (p.material_index, p.name.as_str(), p.value.as_str())).collect::<Vec<_>>(), vec![(1, "yOffset", "1 "), (1, "hideSectionStates", "1 0 1 1 ")]);
    // ändern
    m.execute(Command::SetInstanceParameter { shape: s1, material_index: 1, name: "yOffset".into(), value: Some("2 ".into()) }).unwrap();
    assert_eq!(m.instance_parameters(s1)[0].value, "2 ");
    // entfernen: leere Einträge und der leere Abschnitt verschwinden
    for (shape, mi, name) in [(s1, 1, "yOffset"), (s1, 1, "hideSectionStates"), (s2, 0, "yOffset")] {
        m.execute(Command::SetInstanceParameter { shape, material_index: mi, name: name.into(), value: None }).unwrap();
    }
    assert_eq!(text(&m), original, "leere Abschnitte werden entfernt");
    assert!(m.execute(Command::SetInstanceParameter { shape: s1, material_index: 0, name: "yOffset".into(), value: None }).is_err());
    assert!(m.execute(Command::SetInstanceParameter { shape: by_name(&m, "g"), material_index: 0, name: "a".into(), value: Some("1 ".into()) }).is_err());
    assert_eq!(m.undo_label(), Some("Reset instance parameter yOffset"));
    while m.undo() {}
    assert_eq!(text(&m), original, "Undo byte-identisch");
    while m.redo() {}
    assert_eq!(text(&m), original);
}

#[test]
fn custom_parameter_command() {
    let mut m = open(MAP);
    let original = text(&m);
    let m1 = m.material(4).unwrap().node;
    m.take_changes();
    // neu (erstes Kind), dann zweiter dahinter, ändern, entfernen
    m.execute(Command::SetCustomParameter { material: m1, name: "a".into(), value: Some("1 2".into()) }).unwrap();
    assert!(m.take_changes().materials_changed);
    m.execute(Command::SetCustomParameter { material: m1, name: "b".into(), value: Some("3".into()) }).unwrap();
    assert_eq!(m.material(4).unwrap().custom_parameters, vec![("a".to_string(), "1 2".to_string()), ("b".to_string(), "3".to_string())]);
    m.execute(Command::SetCustomParameter { material: m1, name: "a".into(), value: Some("0.5 0.5".into()) }).unwrap();
    assert!(m.take_changes().materials_changed);
    let t = text(&m);
    assert!(t.contains("<CustomParameter name=\"a\" value=\"0.5 0.5\"/>\n      <CustomParameter name=\"b\" value=\"3\"/>"), "{t}");
    m.execute(Command::SetCustomParameter { material: m1, name: "a".into(), value: None }).unwrap();
    assert_eq!(m.material(4).unwrap().custom_parameters, vec![("b".to_string(), "3".to_string())]);
    assert!(m.execute(Command::SetCustomParameter { material: m1, name: "a".into(), value: None }).is_err());
    assert!(m.execute(Command::SetCustomParameter { material: by_name(&m, "g"), name: "a".into(), value: Some("1".into()) }).is_err());
    assert_eq!(m.undo_label(), Some("Reset shader parameter a"));
    while m.undo() {}
    assert_eq!(text(&m), original, "Undo byte-identisch");
}

#[test]
fn material_texture_command() {
    let mut m = open(MAP);
    let original = text(&m);
    let m1 = m.material(4).unwrap().node;
    let m2 = m.material(5).unwrap().node;
    m.take_changes();
    // neue Datei + neuer Slot in einem leeren (offenen) Material
    m.execute(Command::SetMaterialTexture { material: m1, slot: "Texture".into(), filename: Some("textures/c_diffuse.png".into()) }).unwrap();
    let c = m.take_changes();
    assert!(c.files_changed && c.materials_changed);
    let f = m.files().iter().find(|f| f.filename == "textures/c_diffuse.png").unwrap();
    assert_eq!(f.file_id, 4, "max(fileId) + 1");
    assert_eq!(m.material(4).unwrap().diffuse_file, Some(4));
    let t = text(&m);
    assert!(t.contains("    <File fileId=\"4\" filename=\"textures/c_diffuse.png\"/>\n  </Files>"), "{t}");
    assert!(t.contains("<Material name=\"m1\" materialId=\"4\" diffuseColor=\"0.5 0.25 1 1\">\n      <Texture fileId=\"4\"/>\n    </Material>"), "{t}");
    // vorhandene Datei wiederverwenden, Slot zwischen Normalmap und CustomParameter
    m.execute(Command::SetMaterialTexture { material: m2, slot: "Glossmap".into(), filename: Some("$data/shared/a_diffuse.png".into()) }).unwrap();
    assert_eq!(m.files().len(), 4, "keine neue Datei");
    let t = text(&m);
    assert!(t.contains("<Normalmap fileId=\"2\"/>\n      <Glossmap fileId=\"1\"/>\n      <CustomParameter"), "{t}");
    // vorhandenen Slot umhängen (Attribute bleiben), bumpDepth über SetAttribute
    let nm = m.material(5).unwrap().slot_node("Normalmap").unwrap();
    m.execute(Command::SetAttribute { node: nm, name: "bumpDepth".into(), value: Some("0.5".into()) }).unwrap();
    m.execute(Command::SetMaterialTexture { material: m2, slot: "Normalmap".into(), filename: Some("textures/c_diffuse.png".into()) }).unwrap();
    let mat = m.material(5).unwrap();
    assert_eq!((mat.normal_file, mat.bump_depth), (Some(4), Some(0.5)));
    // entfernen
    m.execute(Command::SetMaterialTexture { material: m2, slot: "Texture".into(), filename: None }).unwrap();
    assert_eq!(m.material(5).unwrap().diffuse_file, None);
    assert!(m.execute(Command::SetMaterialTexture { material: m2, slot: "Texture".into(), filename: None }).is_err());
    assert!(m.execute(Command::SetMaterialTexture { material: by_name(&m, "g"), slot: "Texture".into(), filename: None }).is_err());
    assert!(m.execute(Command::SetMaterialTexture { material: m2, slot: "a b".into(), filename: Some("x".into()) }).is_err());
    assert_eq!(m.undo_label(), Some("Remove Texture"));
    while m.undo() {}
    assert_eq!(text(&m), original, "Undo byte-identisch");
    assert_eq!(m.material(5).unwrap().diffuse_file, Some(1));
    assert_eq!(m.files().len(), 3);
}

#[test]
fn custom_map_assignment_preserves_other_maps_and_undoes_exactly() {
    let src = MAP.replace(
        r#"<CustomParameter name="p" value="1 2 3 4"/>"#,
        "<CustomParameter name=\"p\" value=\"1 2 3 4\"/>\n      <Custommap name=\"otherMap\" fileId=\"2\"/>",
    );
    let mut m = open(&src);
    let material = m.material(5).unwrap().node;
    let assign = |filename: Option<&str>| Command::SetCustomMap {
        material,
        name: "mSparklesNormal".into(),
        filename: filename.map(str::to_owned),
    };

    m.execute(assign(Some("textures/sparkles.png"))).unwrap();
    let with_override = text(&m);
    assert!(with_override.contains(r#"<Custommap name="mSparklesNormal" fileId="4"/>"#));
    assert_eq!(text(&open(&with_override)), with_override);
    assert_eq!(m.file(4).unwrap().filename, "textures/sparkles.png");

    m.execute(assign(Some("textures/b_normal.png"))).unwrap();
    let maps = &m.material(5).unwrap().custom_maps;
    assert_eq!(maps.iter().map(|cm| (cm.name.as_str(), cm.file_id)).collect::<Vec<_>>(), [("otherMap", 2), ("mSparklesNormal", 2)]);
    assert_eq!(m.files().len(), 4);
    assert_eq!(m.material(5).unwrap().normal_file, Some(2));

    m.execute(assign(None)).unwrap();
    let maps = &m.material(5).unwrap().custom_maps;
    assert_eq!(maps.len(), 1);
    assert_eq!(maps[0].name, "otherMap");
    assert!(m.undo());
    assert!(m.undo());
    assert_eq!(text(&m), with_override);
    assert!(m.undo());
    assert_eq!(text(&m), src);
    assert!(m.redo());
    assert_eq!(text(&m), with_override);
}

#[test]
fn material_fields_from_attributes() {
    let src = MAP.replace(
        r#"<Material name="m2" materialId="5">"#,
        r#"<Material name="m2" materialId="5" specularColor="0.8 1 0.25" emissiveColor="1 0.5 0 1" alphaBlending="true" shadingRate="2x2">"#,
    )
    .replace(r#"<Normalmap fileId="2"/>"#, r#"<Normalmap fileId="2" bumpDepth="0.4"/><Emissivemap fileId="1"/>"#);
    let m = open(&src);
    let mat = m.material(5).unwrap();
    assert_eq!(mat.specular_color, Some([0.8, 1.0, 0.25]));
    assert_eq!(mat.emissive_color, Some([1.0, 0.5, 0.0, 1.0]));
    assert_eq!(mat.bump_depth, Some(0.4));
    assert_eq!(mat.emissive_file, Some(1));
    assert_eq!(mat.shading_rate.as_deref(), Some("2x2"));
    assert!(mat.alpha_blending);
    assert_eq!(mat.slot_file("Normalmap"), Some(2));
    assert_eq!(m.material(4).unwrap().specular_color, None);
}

#[test]
fn undo_redo_byte_identical() {
    check_undo_redo(MAP, all_commands);
    // each command on its own
    let n = all_commands(&open(MAP)).len();
    for i in 0..n {
        check_undo_redo(MAP, |m| vec![all_commands(m).swap_remove(i)]);
    }
}

#[test]
fn undo_redo_byte_identical_non_canonical() {
    // CRLF, odd spacing, single quotes: undo must still restore the exact bytes
    let src = MAP.replace('\n', "\r\n").replace("<Shape name=\"s1\"", "<Shape  name = 's1'");
    check_undo_redo(&src, all_commands);
}

#[test]
fn transactions_and_merging() {
    let mut m = open(MAP);
    let original = text(&m);
    let g = by_name(&m, "g");
    m.begin_transaction("drag");
    for i in 0..10 {
        let t = Transform { translation: Vec3::new(i as f32, 0.0, 0.0), ..Default::default() };
        m.execute(Command::SetTransform { node: g, transform: t }).unwrap();
    }
    m.commit_transaction();
    assert_eq!(m.undo_label(), Some("drag"));
    assert!(m.undo());
    assert!(!m.can_undo());
    assert_eq!(text(&m), original);
    assert!(m.redo());
    assert!(text(&m).contains("<TransformGroup name=\"g\" translation=\"9 0 0\""));

    // execute_all rolls back on error
    let before = text(&m);
    let r = m.execute_all(
        "batch",
        [
            Command::Rename { node: g, name: "x".into() },
            Command::MoveNode { node: g, new_parent: Some(by_name(&m, "s1")), index: None, keep_world: false }, // cycle
        ],
    );
    assert!(matches!(r, Err(SceneError::Edit(i3dxml::EditError::Cycle))), "{r:?}");
    assert_eq!(text(&m), before);
    assert_eq!(m.undo_label(), Some("drag"));

    // cancel
    m.begin_transaction("t");
    m.execute(Command::DeleteNode { node: g }).unwrap();
    m.cancel_transaction();
    assert_eq!(text(&m), before);
    assert!(m.is_node(g));
}

/// Gizmo drag of a multi-selection: one batched command per frame must merge into a single delta,
/// otherwise the open transaction grows by one delta per node and frame.
#[test]
fn batched_transforms_merge_inside_transaction() {
    let mut m = open(MAP);
    let original = text(&m);
    let g = by_name(&m, "g");
    let s2 = by_name(&m, "s2");
    m.begin_transaction("Transform");
    for i in 1..=20 {
        let t = Transform { translation: Vec3::new(i as f32, 0.0, 0.0), ..Default::default() };
        m.execute(Command::SetTransforms { nodes: vec![(g, t), (s2, t)] }).unwrap();
    }
    assert_eq!(m.transaction_len(), Some(1), "frames of one drag merge into one delta");
    m.commit_transaction();
    assert_eq!(m.local_transform(g).translation, Vec3::new(20.0, 0.0, 0.0));
    assert_eq!(m.local_transform(s2).translation, Vec3::new(20.0, 0.0, 0.0));
    let c = m.take_changes();
    assert!(c.transforms_changed.contains(&g) && c.transforms_changed.contains(&s2));
    assert!(m.undo());
    assert!(!m.can_undo());
    assert_eq!(text(&m), original);
}

/// Dragging replaces the previous step: the string buffer must not grow with every frame, components that return
/// to their start keep their text, and undo stays byte-exact.
#[test]
fn dragging_does_not_grow_the_document() {
    let mut m = open(MAP);
    let original = text(&m);
    let nodes = [by_name(&m, "g"), by_name(&m, "s2")];
    let start = nodes.map(|n| m.local_transform(n));
    let revision = m.content_revision();
    let step = |m: &mut MapDocument, x: f32| {
        let moved = |i: usize| Transform { translation: start[i].translation + Vec3::X * x, ..start[i] };
        m.execute(Command::SetTransforms { nodes: vec![(nodes[0], moved(0)), (nodes[1], moved(1))] }).unwrap();
    };
    m.begin_transaction("Ziehen");
    step(&mut m, 1.0);
    let len = m.document().text_len();
    for i in 0..500 {
        step(&mut m, (i % 9 + 1) as f32);
    }
    assert!(m.document().text_len() <= len + 16);
    assert_eq!(m.content_revision(), revision, "Caches without world matrices stay valid");
    assert!(m.revision() > revision);
    let g = m.subtree_revision(nodes[0]);
    step(&mut m, 77.0);
    assert_ne!(m.subtree_revision(nodes[0]), g);
    step(&mut m, 0.0);
    assert_eq!(text(&m), original);
    step(&mut m, 2.5);
    let moved = text(&m);
    m.commit_transaction();
    // a later edit appends behind the drag and must not be cut off
    m.execute(Command::Rename { node: nodes[0], name: "neuer Name".into() }).unwrap();
    assert!(m.undo() && m.undo());
    assert_eq!(text(&m), original);
    assert!(m.redo());
    assert_eq!(text(&m), moved);
}

#[test]
fn deleting_many_nodes_is_one_edit() {
    let mut m = open(MAP);
    let original = text(&m);
    let g = by_name(&m, "g");
    let mut nodes: Vec<_> = m.subtree(g).to_vec();
    nodes.push(by_name(&m, "s2"));
    nodes.reverse();
    nodes.push(g);
    let out = m.execute_all("Delete", nodes.iter().map(|&node| Command::DeleteNode { node })).unwrap();
    assert_eq!(out.len(), nodes.len(), "one result per command");
    assert!(nodes.iter().all(|&n| !m.is_node(n)));
    let deleted = text(&m);
    assert!(m.undo());
    assert_eq!(text(&m), original);
    assert!(m.redo());
    assert_eq!(text(&m), deleted);
    assert!(m.undo() && !m.can_undo());
    assert!(m.execute(Command::DeleteNodes { nodes: vec![g, m.document().root()] }).is_err());
    assert_eq!(text(&m), original);
}

#[test]
fn attribute_edits_of_many_nodes_combine() {
    let mut m = open(MAP);
    let original = text(&m);
    let nodes = [by_name(&m, "g"), by_name(&m, "s2")];
    m.begin_transaction("Ziehen");
    for i in 0..50 {
        let edits = nodes.map(|node| Command::SetAttribute { node, name: "clipDistance".into(), value: Some(i.to_string()) });
        m.execute_all("View distance", edits).unwrap();
        // a pose step in between must not cut off the strings of the attributes
        m.execute(Command::SetTransform { node: nodes[0], transform: Transform { translation: Vec3::X * i as f32, ..Default::default() } }).unwrap();
    }
    let changed = text(&m);
    assert!(changed.matches("clipDistance=\"49\"").count() == 2);
    m.commit_transaction();
    assert!(m.undo());
    assert_eq!(text(&m), original);
    assert!(m.redo());
    assert_eq!(text(&m), changed);
}

#[test]
fn change_events_and_modified() {
    let mut m = open(MAP);
    assert!(!m.is_modified());
    let g = by_name(&m, "g");
    let s2 = by_name(&m, "s2");
    m.execute(Command::SetTransform { node: g, transform: Transform { translation: Vec3::Y, ..Default::default() } })
        .unwrap();
    assert!(m.is_modified());
    let c = m.take_changes();
    assert!(!c.structure_changed);
    assert!(c.attributes_changed.is_empty(), "moving is no other attribute change");
    assert_eq!(c.transforms_changed.len(), 5, "whole subtree of g");
    assert!(c.transforms_changed.contains(&s2));
    assert!(m.world_matrix(s2).unwrap().transform_point3(Vec3::ZERO).abs_diff_eq(Vec3::new(0.0, 2.0, 0.0), 1e-6));
    // rename: no transform change
    m.execute(Command::Rename { node: g, name: "gg".into() }).unwrap();
    let c = m.take_changes();
    assert!(c.transforms_changed.is_empty());
    // delete: removed nodes
    m.selection.set([s2, g]);
    m.execute(Command::DeleteNode { node: g }).unwrap();
    assert!(m.selection.is_empty(), "deleted nodes leave the selection");
    let c = m.take_changes();
    assert!(c.structure_changed);
    assert_eq!(c.removed.len(), 5);
    m.undo();
    let c = m.take_changes();
    assert_eq!(c.added.len(), 5);
    assert!(c.removed.is_empty());
    // material edit -> tables
    let mat = m.material(4).unwrap().node;
    m.execute(Command::SetAttribute { node: mat, name: "diffuseColor".into(), value: Some("1 0 0 1".into()) }).unwrap();
    assert!(m.take_changes().materials_changed);
    assert_eq!(m.material(4).unwrap().diffuse_color, Some([1.0, 0.0, 0.0, 1.0]));
    while m.undo() {}
    assert!(!m.is_modified());
}

#[test]
fn create_node_ids_and_index() {
    let mut m = open(MAP);
    let g = by_name(&m, "g");
    let out = m
        .execute(Command::CreateNode {
            parent: Some(g),
            index: Some(1),
            tag: "TransformGroup".into(),
            attrs: vec![("nodeId".into(), "99".into()), ("translation".into(), "0 5 0".into()), ("name".into(), "n".into())],
        })
        .unwrap();
    let n = out.created.unwrap();
    let names: Vec<String> = m.children(g).into_iter().map(|c| m.name(c)).collect();
    assert_eq!(names, ["s1", "n", "hidden", "col"]);
    // attributes in GE order regardless of given order
    assert!(text(&m).contains("<TransformGroup name=\"n\" translation=\"0 5 0\" nodeId=\"99\"/>"), "{}", text(&m));
    assert!(m.world_matrix(n).unwrap().transform_point3(Vec3::ZERO).abs_diff_eq(Vec3::new(10.0, 5.0, 0.0), 1e-6));
    let out = m.execute(Command::CreateNode { parent: None, index: Some(0), tag: "Dummy".into(), attrs: vec![] }).unwrap();
    assert_eq!(m.node_id_attr(out.created.unwrap()), Some(100), "fresh nodeId = max + 1");
    assert_eq!(m.roots()[0], out.created.unwrap());
}

#[test]
fn move_keep_world() {
    // A reference cannot be a drop target. Use an ordinary group with the same pose.
    let mut m = open(&MAP.replace("<ReferenceNode", "<TransformGroup"));
    let s1 = by_name(&m, "s1");
    let tree = by_name(&m, "tree");
    let w = m.world_matrix(s1).unwrap();
    m.execute(Command::MoveNode { node: s1, new_parent: Some(tree), index: None, keep_world: true }).unwrap();
    assert_eq!(m.parent(s1), Some(tree));
    assert!(m.world_matrix(s1).unwrap().abs_diff_eq(w, 1e-4));
    let t = m.local_transform(s1);
    assert!(t.translation.abs_diff_eq(Vec3::new(9.0, -2.0, -3.0), 1e-4), "{t:?}");
    let _ = Mat4::IDENTITY;
}

#[test]
fn persp_camera() {
    let mut m = open(MAP);
    let cam = m.persp_camera().unwrap();
    assert_eq!(m.name(cam), "persp");
    assert_eq!(m.local_transform(cam).rotation_deg, Vec3::new(-23.8101, 65.4774, 1.28564e-06));
    m.set_persp_camera(Vec3::new(1.0, 200.5, -3.25), Vec3::new(-45.0, 0.000001, 180.0)).unwrap();
    assert!(text(&m).contains(
        r#"<Camera name="persp" translation="1 200.5 -3.25" rotation="-45 1e-06 180" visibility="false" nodeId="10""#
    ));
    assert!(!m.is_modified(), "camera move is not a document modification");
    // missing persp is created
    let mut m = open(&MAP.replace("<Camera name=\"persp\"", "<Camera name=\"other\""));
    assert!(m.persp_camera().is_none());
    let cam = m.set_persp_camera(Vec3::ONE, Vec3::ZERO).unwrap();
    assert_eq!(m.persp_camera(), Some(cam));
    assert_eq!(m.roots().last(), Some(&cam));
}

#[test]
fn persp_preserves_mod_root_on_save_and_reload() {
    let mut m = open(r#"<i3D><Scene><TransformGroup name="mod" nodeId="1"/></Scene></i3D>"#);
    let dir = common::scratch("persp_mod");
    let path = dir.join("mod.i3d");
    for pos in [Vec3::ONE, Vec3::new(4.5, 6.0, -8.0)] {
        let rot = Vec3::new(-20.0, 90.0, 0.0);
        m.save_with(&path, &SaveOptions { persp: Some((pos, rot)), ..Default::default() }).unwrap();
        m = open(&std::fs::read_to_string(&path).unwrap());
        let cam = m.persp_camera().unwrap();
        assert_eq!(m.roots(), [by_name(&m, "mod"), cam]);
        assert_eq!(m.attr(cam, "visibility").as_deref(), Some("false"));
        assert_eq!(m.local_transform(cam).translation, pos);
        assert_eq!(m.local_transform(cam).rotation_deg, rot);
    }
}

#[test]
fn save_and_protection() {
    let dir = common::scratch("model_save");
    let fake_game = dir.join("Farming Simulator 25");
    std::fs::create_dir_all(fake_game.join("data/maps")).unwrap();
    let src = dir.join("src/t.i3d");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, MAP.as_bytes()).unwrap();
    let mut m = MapDocument::open_with(
        &src,
        scene::OpenOptions { paths: PathConfig::with_game_dir(&fake_game), load_shapes: false },
    )
    .unwrap();

    // protected: nothing is written
    let target = fake_game.join("data/maps/t.i3d");
    let err = m.save(&target).unwrap_err();
    assert!(matches!(err, SceneError::ProtectedPath(_)), "{err}");
    assert!(!target.exists());
    let sneaky = dir.join("src/../Farming Simulator 25/data/x.i3d");
    assert!(matches!(m.save(&sneaky), Err(SceneError::ProtectedPath(_))));
    assert!(!fake_game.join("data/x.i3d").exists());
    // also with persp update requested: error before touching the doc
    assert!(m.save_with(&target, &SaveOptions { persp: Some((Vec3::ONE, Vec3::ONE)), ..Default::default() }).is_err());
    assert!(!text(&m).contains("translation=\"1 1 1\""));

    // unchanged save -> identical
    let out = dir.join("out/t.i3d");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let rep = m.save(&out).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), MAP.as_bytes());
    assert!(rep.shapes.is_none(), "no shapes file at the source -> nothing to copy");
    assert_eq!(rep.missing_relative_files, ["textures/b_normal.png", "trees/tree.i3d"]);
    // edit + save
    let g = by_name(&m, "g");
    m.execute(Command::Rename { node: g, name: "saved".into() }).unwrap();
    assert!(m.is_modified());
    m.save(&out).unwrap();
    assert!(!m.is_modified());
    let back = MapDocument::open_with(&out, scene::OpenOptions { paths: PathConfig::with_game_dir(&fake_game), load_shapes: false }).unwrap();
    assert!(back.find_by_name("saved").is_some());
    m.undo();
    assert!(m.is_modified(), "undo past the save point");
}

#[test]
fn default_basegame_is_protected() {
    let c = PathConfig::default();
    assert!(c.is_protected(std::path::Path::new(
        "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/mapUS/mapUS.i3d"
    )));
    assert_eq!(
        c.resolve(std::path::Path::new("D:/x"), "$data/maps/mapUS/mapUS.i3d"),
        std::path::PathBuf::from("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/maps/mapUS/mapUS.i3d")
    );
}
