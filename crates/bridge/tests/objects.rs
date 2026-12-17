//! Lichter, Kameras, Splines, Kopien und Benutzerattribute ohne Blender (simuliertes Rückpaket); mit echtem Blender:
//! `blender_objects.rs`.

mod common;

use bridge::package::{CurveIn, ObjectIn, ReturnManifest};
use bridge::ReturnPackage;
use common::*;
use scene::MapDocument;
use serde_json::json;

fn start(name: &str) -> (MapDocument, bridge::Session, ReturnPackage) {
    let (map, path) = all_types(name);
    let dir = path.with_file_name("sitzung");
    let (session, man) = bridge::export(&map, &[], &dir, name).unwrap();
    let pkg = simulate(&dir, &man);
    (map, session, pkg)
}

fn obj<'a>(man: &'a mut ReturnManifest, name: &str) -> &'a mut ObjectIn {
    man.objects.iter_mut().find(|o| o.name == name).unwrap()
}

/// Wie Umschalt+D: gleiche Daten, neue uid, Vorlage vermerkt.
fn duplicate(pkg: &mut ReturnPackage, name: &str, uid: &str) -> String {
    let mut o = obj(&mut pkg.man, name).clone();
    o.sources = vec![o.uid.clone()];
    o.uid = uid.into();
    o.name = format!("{name}Kopie");
    let new = o.name.clone();
    pkg.man.objects.push(o);
    new
}

fn texts(p: &bridge::Plan) -> Vec<&str> {
    p.lines.iter().map(|l| l.text.as_str()).collect()
}

fn send(map: &mut MapDocument, session: &mut bridge::Session, pkg: &ReturnPackage) -> Vec<String> {
    let plan = bridge::plan(map, session, pkg).unwrap();
    let t = texts(&plan).iter().map(|s| s.to_string()).collect();
    bridge::apply(map, session, &plan).unwrap();
    let again = bridge::plan(map, session, pkg).unwrap();
    assert!(again.is_empty(), "erneutes Senden ändert nichts: {:#?}", again.lines);
    t
}

/// Attribute ohne nodeId/name (Vergleich Vorlage ↔ Kopie).
fn attrs(map: &MapDocument, name: &str) -> Vec<(String, String)> {
    let n = map.find_by_name(name).unwrap();
    map.attrs(n).into_iter().filter(|(k, _)| k != "nodeId" && k != "name").collect()
}

#[test]
fn unchanged_objects_of_all_types_give_an_empty_plan() {
    let (map, session, pkg) = start("obj-noop");
    assert_eq!(pkg.man.curves.len(), 3);
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.is_empty() && plan.warnings.is_empty(), "{:#?} {:#?}", plan.lines, plan.warnings);
}

#[test]
fn duplicates_keep_type_attributes_bones_and_hidden_data() {
    let (mut map, mut session, mut pkg) = start("obj-dup");
    let all = ["punkt", "spot", "sonne", "kamera", "weit", "offen", "ring", "wuerfel", "haut", "navi", "bach", "notiz", "referenz"];
    for (i, n) in all.iter().enumerate() {
        duplicate(&mut pkg, n, &format!("b{i:02}"));
    }
    // Blender kopiert Kurvendaten mit: eigene uid, gleiche Punkte
    let mut c = pkg.man.curves.iter().find(|c| c.uid == "s1").unwrap().clone();
    c.sources = vec![c.uid.clone()];
    c.uid = "bkurve".into();
    pkg.man.curves.push(c);
    obj(&mut pkg.man, "offenKopie").curve = Some("bkurve".into());
    let t = send(&mut map, &mut session, &pkg);
    assert_eq!(t.iter().filter(|l| l.starts_with("Neu: ")).count(), all.len(), "{t:#?}");
    for n in all {
        let copy = format!("{n}Kopie");
        assert_eq!(map.tag(map.find_by_name(&copy).unwrap()), map.tag(map.find_by_name(n).unwrap()), "{n}");
        let (mut a, mut b) = (attrs(&map, n), attrs(&map, &copy));
        if n == "offen" {
            a.retain(|x| x.0 != "shapeId");
            b.retain(|x| x.0 != "shapeId");
        }
        a.sort();
        b.sort();
        assert_eq!(b, a, "{n}");
    }
    let node = |n: &str| map.find_by_name(n).unwrap();
    assert_eq!(map.spline(node("offenKopie")).unwrap().points, map.spline(node("offen")).unwrap().points);
    let user = |n: &str| map.user_attributes(node(n)).into_iter().map(|a| (a.name, a.kind, a.value)).collect::<Vec<_>>();
    assert_eq!(user("offenKopie"), user("offen"));
    assert_eq!(map.instance_parameters(node("wuerfelKopie")), map.instance_parameters(node("wuerfel")));
    assert!(map.undo() && !map.can_undo(), "ein Undo-Schritt");
}

/// Skelett samt Haut kopiert: die Kopie hängt an den kopierten Bones.
#[test]
fn copied_skeleton_rebinds_the_copied_skin() {
    let (mut map, mut session, mut pkg) = start("obj-skin");
    for (n, u) in [("skelett", "bs"), ("knochen1", "b1"), ("knochen2", "b2"), ("haut", "bh")] {
        duplicate(&mut pkg, n, u);
    }
    for n in ["knochen1Kopie", "knochen2Kopie", "hautKopie"] {
        obj(&mut pkg.man, n).parent = Some("bs".into());
    }
    send(&mut map, &mut session, &pkg);
    let id = |n: &str| map.node_id_attr(map.find_by_name(n).unwrap()).unwrap();
    let haut = map.find_by_name("hautKopie").unwrap();
    assert_eq!(map.attr(haut, "skinBindNodeIds").unwrap(), format!("{} {}", id("knochen1Kopie"), id("knochen2Kopie")));
    assert_eq!(map.attr(haut, "shapeId").as_deref(), Some("5"));
}

/// Kopiertes und danach geändertes Mesh: eigene shapeId, Rest (Skin, Tangenten, unveränderte Vertices) bitgenau.
#[test]
fn edited_mesh_copy_keeps_the_rest_of_its_source() {
    let (mut map, mut session, mut pkg) = start("obj-meshcopy");
    duplicate(&mut pkg, "haut", "bh");
    obj(&mut pkg.man, "hautKopie").mesh = Some("bmesh".into());
    let src = &pkg.meshes["s5"];
    let mut copy = bridge::apply::RawMesh { info: src.info.clone(), ret: src.ret.clone(), groups: src.groups.clone() };
    copy.info.uid = "bmesh".into();
    copy.info.sources = vec!["s5".into()];
    pkg.meshes.insert("bmesh".into(), copy);
    send(&mut map, &mut session, &pkg);
    let id = |map: &MapDocument| map.attr(map.find_by_name("hautKopie").unwrap(), "shapeId").unwrap().parse::<u32>().unwrap();
    assert_eq!(id(&map), 5, "unverändert: dieselbe shapeId");

    pkg.meshes.get_mut("bmesh").unwrap().ret.verts[0][0] += 0.25;
    let t = send(&mut map, &mut session, &pkg);
    assert_ne!(id(&map), 5, "{t:#?}");
    let (a, b) = (map.shape_entity(5).unwrap().as_mesh().unwrap(), map.shape_entity(id(&map)).unwrap().as_mesh().unwrap());
    assert_eq!((&a.skin, &a.indices, &a.uvs), (&b.skin, &b.indices, &b.uvs));
    let moved = a.positions.iter().zip(&b.positions).filter(|(x, y)| x != y).count();
    assert!((1..=4).contains(&moved), "{moved}");
}

#[test]
fn new_light_and_camera_get_complete_attributes() {
    let (mut map, mut session, mut pkg) = start("obj-new");
    let new = |uid: &str, name: &str, tag: &str, a: serde_json::Value| ObjectIn {
        uid: uid.into(),
        name: name.into(),
        tag: tag.into(),
        matrix: scene::glam::Mat4::IDENTITY.to_cols_array(),
        scale: [1.0; 3],
        attrs: serde_json::from_value(a).unwrap(),
        ..Default::default()
    };
    pkg.man.objects.push(new(
        "bl",
        "neuesLicht",
        "Light",
        json!({"type": "spot", "color": [1.0, 0.5, 0.25], "range": 20.0, "castShadowMap": false, "emitDiffuse": true, "emitSpecular": true, "coneAngle": 45.0}),
    ));
    pkg.man.objects.push(new("bk", "neueKamera", "Camera", json!({"fov": 60.0, "nearClip": 0.1, "farClip": 1000.0, "orthographicHeight": 6.0})));
    send(&mut map, &mut session, &pkg);
    let get = |n: &str, k: &str| map.attr(map.find_by_name(n).unwrap(), k);
    assert_eq!(get("neuesLicht", "type").as_deref(), Some("spot"));
    assert_eq!(get("neuesLicht", "color").as_deref(), Some("1 0.5 0.25"));
    assert_eq!((get("neuesLicht", "coneAngle").as_deref(), get("neuesLicht", "dropOff").as_deref()), (Some("45"), Some("5")));
    assert_eq!((get("neuesLicht", "castShadowMap"), get("neuesLicht", "depthMapBias")), (None, None));
    assert_eq!(get("neueKamera", "fov").as_deref(), Some("60"));
    assert_eq!(get("neueKamera", "farClip").as_deref(), Some("1000"));
}

#[test]
fn light_camera_and_user_attribute_edits_are_single_changes() {
    let (mut map, mut session, mut pkg) = start("obj-edit");
    obj(&mut pkg.man, "spot").attrs.insert("range".into(), json!(25.0));
    obj(&mut pkg.man, "punkt").attrs.remove("clipDistance");
    obj(&mut pkg.man, "kamera").attrs.insert("fov".into(), json!(75.0));
    obj(&mut pkg.man, "sonne").attrs.insert("type".into(), json!("spot"));
    let u = obj(&mut pkg.man, "offen").user_attrs.as_mut().unwrap();
    u.retain(|a| a.0 != "onCreate");
    u.iter_mut().find(|a| a.0 == "speed").unwrap().2 = json!(30.0);
    u.push(("neu".into(), "boolean".into(), json!(true)));
    let t = send(&mut map, &mut session, &pkg);
    for want in [
        "spot: range 18 → 25",
        "punkt: clipDistance 75 → entfernt",
        "kamera: fov 54.4322 → 75",
        "sonne: type directional → spot",
        "sonne: coneAngle – → 60",
        "sonne: dropOff – → 5",
        "offen: Benutzerattribut onCreate Mod.onCreate → –",
        "offen: Benutzerattribut speed 12.50 → 30",
        "offen: Benutzerattribut neu – → true",
    ] {
        assert!(t.iter().any(|l| l == want), "{want}: {t:#?}");
    }
    assert_eq!(t.len(), 9, "{t:#?}");
}

/// In Blender rückgängig gemacht und erneut gesendet: Better GE folgt zurück auf den Exportstand.
#[test]
fn reverting_in_blender_is_transferred() {
    let (mut map, mut session, original) = start("obj-revert");
    let dir = map.path().unwrap().with_file_name("sitzung");
    let man = bridge::package::read_json(&dir.join("manifest.json")).unwrap();
    let mut pkg = simulate(&dir, &man);
    obj(&mut pkg.man, "spot").attrs.insert("range".into(), json!(25.0));
    let o = obj(&mut pkg.man, "kamera");
    o.translation[0] += 3.0;
    o.matrix[12] += 3.0;
    o.name = "kameraNeu".into();
    pkg.man.curves[0].points[1][1] = 7.0;
    pkg.meshes.get_mut("s4").unwrap().ret.verts[0][0] += 0.25;
    let before = (map.shapes().unwrap().entities.clone(), map.document().write());
    assert_eq!(send(&mut map, &mut session, &pkg).len(), 5);
    assert!(map.document().write() != before.1);
    let t = send(&mut map, &mut session, &original);
    assert_eq!(t.len(), 5, "{t:#?}");
    assert_eq!(map.shapes().unwrap().entities, before.0);
    assert!(map.document().write() == before.1, "i3d wieder byte-identisch");
}

#[test]
fn spline_edits_change_only_the_spline() {
    let (mut map, mut session, mut pkg) = start("obj-spline");
    let entities = map.shapes().unwrap().entities.clone();
    let curve = |pkg: &mut ReturnPackage, u: &str, f: &dyn Fn(&mut CurveIn)| f(pkg.man.curves.iter_mut().find(|c| c.uid == u).unwrap());
    curve(&mut pkg, "s1", &|c| c.points[1] = [21.0, 1.0, 80.0]);
    curve(&mut pkg, "s2", &|c| c.closed = false);
    curve(&mut pkg, "s3", &|c| c.kind = "cubic".into());
    let t = send(&mut map, &mut session, &pkg);
    assert_eq!(t.len(), 3, "{t:#?}");
    let s = |id: u32| map.shape_entity(id).unwrap().as_spline().unwrap();
    assert_eq!(s(1).points, [[0.0, 0.0, 0.0], [21.0, 1.0, 80.0], [100.0, 0.5, 0.1]]);
    assert!(!s(2).is_closed());
    assert_eq!(s(3).kind, shapes::SplineKind::Cubic);
    assert_eq!(&map.shapes().unwrap().entities[3..], &entities[3..]);
    assert!(map.take_changes().splines_changed.contains(&1), "Viewport erfährt von der Änderung");
    assert!(map.undo());
    assert_eq!(map.shapes().unwrap().entities, entities);
}

/// UV-Satz und Vertexfarben in Blender ergänzt: kommen an, Geometrie und Subsets bleiben.
#[test]
fn added_uv_set_and_colors_are_transferred() {
    let (mut map, mut session, mut pkg) = start("obj-uv");
    let raw = pkg.meshes.get_mut("s4").unwrap();
    let n = raw.ret.corner_vert.len();
    let uv2: Vec<[f32; 2]> = raw.ret.corner_uv[0].as_ref().unwrap().iter().map(|u| [u[0] * 2.0, u[1] + 1.0]).collect();
    raw.ret.corner_uv[1] = Some(uv2);
    raw.ret.corner_color = Some(vec![[0.1, 0.2, 0.3, 1.0]; n]);
    let before = map.shape_entity(4).unwrap().as_mesh().unwrap().clone();
    let t = send(&mut map, &mut session, &pkg);
    assert!(t.len() == 1 && t[0].contains("neue UV-Sätze/Vertexfarben"), "{t:#?}");
    let m = map.shape_entity(4).unwrap().as_mesh().unwrap();
    assert_eq!((&m.positions, &m.indices, &m.tangents, m.subsets.len()), (&before.positions, &before.indices, &before.tangents, 1));
    let (a, b) = (m.uvs[0].as_ref().unwrap(), m.uvs[1].as_ref().unwrap());
    assert!(a.iter().zip(b).all(|(a, b)| *b == [a[0] * 2.0, a[1] + 1.0]));
    assert_eq!(m.colors.as_ref().unwrap()[0], [0.1, 0.2, 0.3, 1.0]);
    assert_eq!(m.subsets[0].uv_densities.len(), 2);
    map.shapes().unwrap().to_bytes().unwrap();
}
