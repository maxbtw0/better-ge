//! Import der Testmodelle aus Blender (`make_fixtures.py`) und selbst gebauter glTF-Dateien.

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec3};
use model_import::{insert, prepare, read, Imported, Options, Placement, Target};
use scene::{MapDocument, NodeId, PathConfig};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("model-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mod/maps")).unwrap();
        Temp(dir)
    }

    fn map(&self) -> MapDocument {
        let path = self.0.join("mod/maps/map.i3d");
        std::fs::write(self.0.join("mod/modDesc.xml"), "<modDesc/>").unwrap();
        std::fs::write(&path, r#"<i3D name="map" version="1.6"><Files></Files><Materials></Materials><Shapes></Shapes><Scene></Scene></i3D>"#).unwrap();
        MapDocument::open_with(path, scene::OpenOptions { paths: PathConfig::with_game_dir(self.0.join("game")), load_shapes: true }).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn import(map: &mut MapDocument, file: &Path, options: &Options, placement: Placement) -> Imported {
    let model = read(file).unwrap();
    let prepared = prepare(&model, options, &Target::of(map)).unwrap();
    insert(map, prepared, placement).unwrap()
}

fn node(map: &MapDocument, name: &str) -> NodeId {
    map.find_by_name(name).unwrap_or_else(|| panic!("{name} fehlt"))
}

fn bounds(map: &MapDocument, n: NodeId) -> (Vec3, Vec3) {
    let m = map.world_matrix(n).unwrap();
    scene::math::bounds3(map.mesh(n).unwrap().positions.iter().map(|&p| m.transform_point3(p.into()))).unwrap()
}

#[track_caller]
fn close(a: Vec3, b: Vec3) {
    assert!(a.abs_diff_eq(b, 2e-3), "{a} statt {b}");
}

/// Dreiecke zeigen nach außen und passen zu den gespeicherten Normalen (konvexe Körper).
fn check_facing(map: &MapDocument, n: NodeId) {
    let mesh = map.mesh(n).unwrap();
    let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
    let center = mesh.positions.iter().map(|&p| Vec3::from(p)).sum::<Vec3>() / mesh.positions.len() as f32;
    for t in mesh.absolute_indices().chunks_exact(3) {
        let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).normalize();
        assert!(face.dot(p(t[0]) - center) > 0.0, "{}: Dreieck zeigt nach innen", map.name(n));
        assert!(face.dot(mesh.normals.as_ref().unwrap()[t[0] as usize].into()) > 0.99, "{}: Normale passt nicht", map.name(n));
    }
}

fn texture(map: &MapDocument, file: Option<u32>) -> (u32, u32, Vec<u8>) {
    let file = map.file(file.unwrap()).unwrap();
    assert!(file.filename.starts_with("assets/scene/") && file.filename.ends_with(".png"), "{}", file.filename);
    let path = assets::resolve_texture_path(&file.path).unwrap();
    assets::load_rgba(&path, 4096).unwrap()
}

fn check_scene(file: &str) {
    let t = Temp::new(file);
    let mut map = t.map();
    let r = import(&mut map, &fixture(file), &Options::default(), Placement::File);
    let obj = file.ends_with("obj");
    assert_eq!((r.objects, r.triangles), (3, 36), "{file}");
    assert_eq!(r.roots.len(), 1, "gemeinsame Gruppe");

    let body = node(&map, "body");
    let (lo, hi) = bounds(&map, body);
    close(lo, Vec3::new(9.0, 0.0, -22.0));
    close(hi, Vec3::new(11.0, 6.0, -18.0));
    let (lo, hi) = bounds(&map, node(&map, "child"));
    close((lo + hi) / 2.0, Vec3::new(10.0, 6.25, -20.0));
    for name in ["body", "child", "twin"] {
        let n = node(&map, name);
        check_facing(&map, n);
        let s = map.local_transform(n).scale;
        close(s, Vec3::ONE);
    }
    if !obj {
        assert_eq!(map.parent(node(&map, "child")), Some(body), "Hierarchie");
        let capacity = map.user_attributes(body).into_iter().find(|a| a.name == "capacity").expect("Custom Property");
        assert_eq!((capacity.kind.as_str(), capacity.value.as_str()), ("integer", "1200"));
    }

    // Materialien: je Subset eines, in der Reihenfolge der Subsets
    let mesh = map.mesh(body).unwrap();
    assert_eq!(mesh.subsets.len(), 2);
    let ids: Vec<u32> = map.attr(body, "materialIds").unwrap().split(',').map(|s| s.trim().parse().unwrap()).collect();
    let by = |name: &str| map.materials().iter().find(|m| m.name == name).unwrap_or_else(|| panic!("Material {name}"));
    let (paint, steel) = (by("paint"), by("steel"));
    let of = |id: u32| mesh.subsets[ids.iter().position(|&i| i == id).unwrap()].num_indices;
    assert_eq!((of(paint.material_id), of(steel.material_id)), (30, 6));
    let color = steel.diffuse_color.unwrap();
    assert!(color.iter().zip([0.2, 0.4, 0.6, 1.0]).all(|(a, b)| (a - b).abs() < 0.01), "{color:?}");
    let gloss = steel.specular_color.unwrap();
    assert!((gloss[0] - 0.75).abs() < 0.02, "Glätte {gloss:?}");
    if !obj {
        assert!(gloss[2] > 0.99, "Metall {gloss:?}");
    }

    // Texturen: Farbe unten rot, oben blau; v der i3d zeigt nach oben
    let (w, h, px) = texture(&map, paint.diffuse_file);
    assert_eq!((w, h), (8, 8));
    let at = |v: f32| {
        let row = (((1.0 - v) * h as f32) as usize).min(h as usize - 1);
        [px[row * w as usize * 4], px[row * w as usize * 4 + 2]]
    };
    assert!(at(0.1)[0] > 200 && at(0.1)[1] < 50, "unten rot");
    assert!(at(0.9)[1] > 200 && at(0.9)[0] < 50, "oben blau");
    let (_, _, normal) = texture(&map, paint.normal_file);
    assert!((normal[1] as i32 - 191).abs() < 6, "Normal Map unverändert (OpenGL)");
    let uv = mesh.uvs[0].as_ref().unwrap();
    assert!(uv.iter().all(|uv| (0.0..=1.0).contains(&uv[1])), "UVs im Bild");
    assert!(mesh.tangents.is_some());

    // Speichern, neu laden, alles noch da
    let path = map.path().unwrap().to_path_buf();
    map.save(&path).unwrap();
    let again = MapDocument::open_with(&path, scene::OpenOptions { paths: map.path_config().clone(), load_shapes: true }).unwrap();
    let (lo, _) = bounds(&again, node(&again, "body"));
    close(lo, Vec3::new(9.0, 0.0, -22.0));

    // Ein Undo-Schritt
    let mut undo = again;
    import(&mut undo, &fixture(file), &Options::default(), Placement::File);
    assert_eq!(undo.materials().len(), map.materials().len(), "gleiche Materialien werden mitbenutzt");
    assert!(undo.undo());
    assert!(!undo.can_undo());
}

#[test]
fn glb_from_blender() {
    check_scene("scene.glb");
}

#[test]
fn gltf_with_separate_files_from_blender() {
    check_scene("scene.gltf");
}

#[test]
fn fbx_from_blender() {
    check_scene("scene.fbx");
}

#[test]
fn obj_from_blender() {
    check_scene("scene.obj");
}

#[test]
fn embedded_fbx_textures_need_no_files() {
    let t = Temp::new("embedded");
    let mut map = t.map();
    let file = t.0.join("scene.fbx");
    std::fs::copy(fixture("embedded.fbx"), &file).unwrap();
    let r = import(&mut map, &file, &Options::default(), Placement::File);
    assert_eq!((r.textures, r.warnings.len()), (2, 0), "{:?}", r.warnings);
}

/// Text-FBX in Zentimetern mit LOD-Gruppe, wie sie Unreal und Maya schreiben.
#[test]
fn fbx_lod_group_and_centimeters() {
    let t = Temp::new("lod");
    let mut map = t.map();
    let file = t.0.join("lod.fbx");
    let geometry = |id: u32| format!("Geometry: {id}, \"Geometry::g{id}\", \"Mesh\" {{ Vertices: *9 {{ a: 0,0,0,100,0,0,0,100,0 }} PolygonVertexIndex: *3 {{ a: 0,1,-3 }} }}\n");
    let model = |id: u32, name: &str, kind: &str| format!("Model: {id}, \"Model::{name}\", \"{kind}\" {{ Version: 232 }}\n");
    let lod = "NodeAttribute: 9, \"NodeAttribute::l\", \"LodGroup\" { Properties70: { P: \"ThresholdsUsedAsPercentage\", \"bool\", \"\", \"\",0\nP: \"WorldSpace\", \"bool\", \"\", \"\",0\nP: \"Thresholds|Level0\", \"Distance\", \"\", \"\",3000, \"cm\"\n } TypeFlags: \"LodGroup\" }\n";
    let links: String = [(1, 0), (2, 1), (3, 1), (12, 2), (13, 3), (9, 1)].iter().map(|(a, b)| format!("C: \"OO\",{a},{b}\n")).collect();
    let text = format!(
        "; FBX 7.4.0 project file\nFBXHeaderExtension: {{ FBXVersion: 7400 }}\nGlobalSettings: {{ Version: 1000\nProperties70: {{ P: \"UnitScaleFactor\", \"double\", \"Number\", \"\",1\n }} }}\nObjects: {{\n{}{}{}{}{}{lod}}}\nConnections: {{\n{links}}}\n",
        geometry(12), geometry(13), model(1, "group", "LodGroup"), model(2, "near", "Mesh"), model(3, "far", "Mesh")
    );
    std::fs::write(&file, text).unwrap();
    import(&mut map, &file, &Options::default(), Placement::File);
    let (_, hi) = bounds(&map, node(&map, "near"));
    close(hi, Vec3::new(1.0, 1.0, 0.0));
    let group = node(&map, "group");
    assert_eq!(map.children(group).len(), 2);
    assert_eq!(map.attr(group, "lodDistance").as_deref(), Some("0 30"));
}

/// Dieselbe UV an derselben Ecke, egal über welches Format.
#[test]
fn all_formats_agree_on_uvs() {
    let corners = |file: &str| {
        let t = Temp::new(&format!("uv-{file}"));
        let mut map = t.map();
        import(&mut map, &fixture(file), &Options::default(), Placement::File);
        let n = node(&map, "body");
        let (m, world) = (map.mesh(n).unwrap(), map.world_matrix(n).unwrap());
        let mut out: Vec<[i32; 5]> = (0..m.num_vertices())
            .map(|i| {
                let p = world.transform_point3(m.positions[i].into());
                let uv = m.uvs[0].as_ref().unwrap()[i];
                [p.x, p.y, p.z, uv[0], uv[1]].map(|v| (v * 100.0).round() as i32)
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    let glb = corners("scene.glb");
    assert_eq!(glb, corners("scene.fbx"));
    assert_eq!(glb, corners("scene.obj"));
}

#[test]
fn scale_and_placement_keep_objects_unscaled() {
    let t = Temp::new("scale");
    let mut map = t.map();
    let options = Options { scale: 0.5, textures: false, ..Default::default() };
    let point = Vec3::new(100.0, 50.0, -30.0);
    let r = import(&mut map, &fixture("scene.glb"), &options, Placement::At(point));
    let body = node(&map, "body");
    let (lo, hi) = bounds(&map, body);
    close(hi - lo, Vec3::new(1.0, 3.0, 2.0));
    let boxes = ["body", "child", "twin"].map(|n| bounds(&map, node(&map, n)));
    let (lo, hi) = scene::math::bounds3(boxes.into_iter().flat_map(|(a, b)| [a, b])).unwrap();
    close(Vec3::new((lo.x + hi.x) / 2.0, lo.y, (lo.z + hi.z) / 2.0), point);
    close(map.local_transform(body).scale, Vec3::ONE);
    assert_eq!(r.textures, 0);
    assert!(!t.0.join("mod/maps/assets").exists());
}

#[test]
fn z_up_obj_is_turned() {
    let t = Temp::new("zup");
    let mut map = t.map();
    let file = t.0.join("tower.obj");
    std::fs::write(&file, "o tower\nv 0 0 0\nv 1 0 0\nv 0 0 5\nf 1 2 3\n").unwrap();
    import(&mut map, &file, &Options { z_up: true, ..Default::default() }, Placement::File);
    let (lo, hi) = bounds(&map, node(&map, "tower"));
    close(lo, Vec3::ZERO);
    close(hi, Vec3::new(1.0, 5.0, 0.0));
    let normal = map.mesh(node(&map, "tower")).unwrap().normals.as_ref().unwrap()[0];
    close(normal.into(), Vec3::Z);
    assert_eq!(map.attr(node(&map, "tower"), "materialIds").map(|s| s.split(',').count()), Some(1), "Standardmaterial");
}

#[test]
fn unsaved_map_needs_saving_only_for_textures() {
    let t = Temp::new("unsaved");
    let map = t.map();
    let model = read(&fixture("scene.glb")).unwrap();
    let target = Target { map_dir: None, ..Target::of(&map) };
    let err = prepare(&model, &Options::default(), &target).err().unwrap().to_string();
    assert!(err.contains("save the map"), "{err}");
    assert!(prepare(&model, &Options { textures: false, ..Default::default() }, &target).is_ok());
}

/// glTF aus einem Dreieck; `patch` ergänzt das JSON.
fn triangle(dir: &Path, patch: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
    use base64::Engine;
    let mut bin: Vec<u8> = Vec::new();
    for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend(v.to_le_bytes());
    }
    // je Punkt vier Bones (Byte), dann vier Gewichte (Byte, normalisiert), dann eine inverse Bindematrix
    bin.extend([0u8; 12]);
    bin.extend([255u8, 0, 0, 0].repeat(3));
    Mat4::from_translation(Vec3::new(0.0, -10.0, 0.0)).to_cols_array().iter().for_each(|v| bin.extend(v.to_le_bytes()));
    // quantisierte UVs
    for v in [0u16, 0, 65535, 0, 0, 65535] {
        bin.extend(v.to_le_bytes());
    }
    let uri = format!("data:application/octet-stream;base64,{}", base64::engine::general_purpose::STANDARD.encode(&bin));
    let mut json = serde_json::json!({
        "asset": {"version": "2.0"},
        "buffers": [{"byteLength": bin.len(), "uri": uri}],
        "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 12}, {"buffer": 0, "byteOffset": 48, "byteLength": 12}, {"buffer": 0, "byteOffset": 60, "byteLength": 64}, {"buffer": 0, "byteOffset": 124, "byteLength": 12}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4"},
            {"bufferView": 2, "componentType": 5121, "normalized": true, "count": 3, "type": "VEC4"},
            {"bufferView": 3, "componentType": 5126, "count": 1, "type": "MAT4"},
            {"bufferView": 4, "componentType": 5123, "normalized": true, "count": 3, "type": "VEC2"}],
        "meshes": [{"name": "tri", "primitives": [{"attributes": {"POSITION": 0}}]}],
        "nodes": [{"name": "tri", "mesh": 0}],
        "scenes": [{"nodes": [0]}]
    });
    patch(&mut json);
    let file = dir.join("tri.gltf");
    std::fs::write(&file, json.to_string()).unwrap();
    file
}

#[test]
fn skinned_mesh_arrives_in_the_pose_of_the_file() {
    let t = Temp::new("skin");
    let mut map = t.map();
    let file = triangle(&t.0, |j| {
        j["meshes"][0]["primitives"][0]["attributes"] = serde_json::json!({"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2});
        j["skins"] = serde_json::json!([{"joints": [1], "inverseBindMatrices": 3}]);
        // Der Node des Meshes selbst zählt bei Skins nicht, nur die Bones.
        j["nodes"] = serde_json::json!([{"name": "tri", "mesh": 0, "skin": 0, "translation": [7, 7, 7]}, {"name": "bone", "translation": [3, 10, 0]}]);
        j["scenes"][0]["nodes"] = serde_json::json!([0, 1]);
    });
    let r = import(&mut map, &file, &Options::default(), Placement::File);
    let (lo, hi) = bounds(&map, node(&map, "tri"));
    close(lo, Vec3::new(3.0, 0.0, 0.0));
    close(hi, Vec3::new(4.0, 1.0, 0.0));
    assert!(map.find_by_name("bone").is_none(), "leere Bones entfallen");
    assert!(r.warnings.iter().any(|w| w.contains("Skinning")), "{:?}", r.warnings);
}

#[test]
fn quantized_uvs_and_texture_transform() {
    let t = Temp::new("quant");
    let mut map = t.map();
    let file = triangle(&t.0, |j| {
        j["extensionsRequired"] = serde_json::json!(["KHR_mesh_quantization", "KHR_texture_transform"]);
        j["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = 4.into();
        j["meshes"][0]["primitives"][0]["material"] = 0.into();
        j["images"] = serde_json::json!([{"uri": "fehlt.png"}]);
        j["textures"] = serde_json::json!([{"source": 0}]);
        let transform = serde_json::json!({"KHR_texture_transform": {"scale": [2, 2], "offset": [0.5, 0]}});
        j["materials"] = serde_json::json!([{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0, "extensions": transform}}}]);
    });
    let r = import(&mut map, &file, &Options::default(), Placement::File);
    let mut uv = map.mesh(node(&map, "tri")).unwrap().uvs[0].clone().unwrap();
    uv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(uv, [[0.5, -1.0], [0.5, 1.0], [2.5, 1.0]]);
    assert!(r.warnings.iter().any(|w| w.contains("not found: fehlt")), "{:?}", r.warnings);
}

#[test]
fn mirrored_nodes_keep_facing_and_place_lights() {
    let t = Temp::new("mirror");
    let mut map = t.map();
    let file = triangle(&t.0, |j| {
        j["nodes"] = serde_json::json!([{"name": "tri", "mesh": 0, "scale": [-100, 100, 100], "children": [1]}, {"name": "lamp", "translation": [0.02, 0, 0], "extensions": {"KHR_lights_punctual": {"light": 0}}}]);
        j["extensions"] = serde_json::json!({"KHR_lights_punctual": {"lights": [{"type": "spot", "color": [1, 0.5, 0], "range": 12, "spot": {"outerConeAngle": 0.5}}]}});
    });
    import(&mut map, &file, &Options { lights: true, ..Default::default() }, Placement::File);
    let tri = node(&map, "tri");
    close(map.local_transform(tri).scale, Vec3::ONE);
    let (lo, hi) = bounds(&map, tri);
    close(lo, Vec3::new(-100.0, 0.0, 0.0));
    close(hi, Vec3::new(0.0, 100.0, 0.0));
    let m = map.mesh(tri).unwrap();
    let p: Vec<Vec3> = m.indices_u32().iter().map(|&i| m.positions[i as usize].into()).collect();
    assert!((p[1] - p[0]).cross(p[2] - p[0]).z > 0.0, "Vorderseite bleibt vorn");
    let lamp = node(&map, "lamp");
    close(map.world_matrix(lamp).unwrap().w_axis.truncate(), Vec3::new(-2.0, 0.0, 0.0));
    assert_eq!(map.attr(lamp, "type").as_deref(), Some("spot"));
    assert_eq!(map.attr(lamp, "range").as_deref(), Some("12"));
}

#[test]
fn broken_files_report_errors() {
    let t = Temp::new("broken");
    let mut cases: Vec<PathBuf> = Vec::new();
    for (name, bytes) in [("a.glb", &b"glTF\x02\0\0\0\xff\xff\xff\xff\xff\xff\xff\xffJSON"[..]), ("b.fbx", b"Kaydara FBX Binary  \0\x1a\0"), ("c.obj", b"nichts"), ("d.gltf", b"{}"), ("e.xyz", b"")] {
        let p = t.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        cases.push(p);
    }
    let edits: [(&str, serde_json::Value); 4] = [
        ("/accessors/0/count", 4_000_000_000u64.into()),
        ("/bufferViews/0", serde_json::json!({"buffer": 0, "byteOffset": u64::MAX, "byteLength": 36})),
        ("/nodes/0", serde_json::json!({"mesh": 0, "children": [0]})),
        ("/extensionsRequired", serde_json::json!(["KHR_draco_mesh_compression"])),
    ];
    for (i, (at, value)) in edits.into_iter().enumerate() {
        let dir = t.0.join(i.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        cases.push(triangle(&dir, |j| match j.pointer_mut(at) {
            Some(v) => *v = value,
            None => j["extensionsRequired"] = value,
        }));
    }
    for file in cases {
        assert!(read(&file).is_err(), "{}", file.display());
    }
}

/// Aufwand der größten üblichen Textur. Nur im Release-Bau aussagekräftig.
#[test]
#[ignore]
fn large_texture_time() {
    let t = Temp::new("large");
    let mut map = t.map();
    let img = image::RgbImage::from_fn(4096, 4096, |x, y| image::Rgb([(x ^ y) as u8, (x * 7 / 5) as u8, (y / 3) as u8]));
    img.save(t.0.join("big.png")).unwrap();
    let file = triangle(&t.0, |j| {
        j["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = 4.into();
        j["meshes"][0]["primitives"][0]["material"] = 0.into();
        j["images"] = serde_json::json!([{"uri": "big.png"}]);
        j["textures"] = serde_json::json!([{"source": 0}]);
        j["materials"] = serde_json::json!([{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}, "normalTexture": {"index": 0}}]);
    });
    let start = std::time::Instant::now();
    let r = import(&mut map, &file, &Options::default(), Placement::File);
    println!("{} Texturen mit 4096 px in {:?}", r.textures, start.elapsed());
}
