//! Lichter, Kameras, Splines und Kopien durch echtes Blender (`cargo test -p bridge -- --ignored`).

mod common;

use common::*;
use scene::MapDocument;

const ACTIONS: &str = r#"
import json, math
import bpy
import better_ge_bridge as bge
from mathutils import Matrix

ctx = bpy.context
def obj(name):
    return next(o for o in bpy.data.objects if o.get("bge_name") == name and not o.get("bge_proxy"))
def send():
    print("BGE_SENT", bge.collect.send(ctx))
def select(*obs):
    bpy.ops.object.select_all(action="DESELECT")
    for o in obs:
        o.select_set(True)
    ctx.view_layer.objects.active = obs[-1]

# 1: unverändert
send()
print("BGE_TYPES", json.dumps({o["bge_name"]: o.type for o in bpy.data.objects if "bge_tag" in o}))
spot, cam = obj("spot").data, obj("kamera").data
print("BGE_SPOT", round(math.degrees(spot.spot_size), 3), round(spot.cutoff_distance, 3), [round(c, 4) for c in spot.color], spot.use_shadow)
print("BGE_CAM", round(math.degrees(cam.angle_y), 4), round(cam.clip_start, 4), cam.clip_end)
# ausgewertete Kurven (Geometry-Nodes-Vorschau)
curves = {}
for n in ("offen", "ring", "gerade"):
    me = obj(n).evaluated_get(ctx.evaluated_depsgraph_get()).to_mesh()
    curves[n] = [list(v.co) for v in me.vertices]
print("BGE_CURVES", json.dumps(curves))

# Seitenleiste ohne Fenster zeichnen: jede angezeigte Property muss es geben
class Layout:
    def __init__(self): self.shown = []
    def row(self, **k): return self
    column = box = row
    def label(self, **k): pass
    def template_list(self, *a, **k): pass
    def operator(self, name, **k):
        mod, op = name.split(".")
        getattr(getattr(bpy.ops, mod), op).get_rna_type()
        return type("Op", (), {})()
    def prop(self, data, path, **k):
        data.path_resolve(path)
        self.shown.append(path)
for n in ("spot", "sonne", "kamera", "offen", "gerade", "wuerfel", "bach", "gruppe"):
    ctx.view_layer.objects.active = obj(n)
    lay = Layout()
    for panel in (bge.ui.BGE_PT_main, bge.ui.BGE_PT_object, bge.ui.BGE_PT_material):
        if not hasattr(panel, "poll") or panel.poll(ctx):
            panel.draw(type("P", (), {"layout": lay})(), ctx)
    print("BGE_PANEL", n, len(lay.shown), "geu_speed" in str(lay.shown))

# 2: bearbeiten
spot.cutoff_distance = 25.0
spot.energy *= 2.0
cam.lens = 50.0
obj("weit").data.clip_end = 600.0
obj("punkt").location.x += 1.0
obj("notiz")["ge_text"] = "neu"
obj("offen")["geu_speed"] = 30.0
obj("offen").data.splines[0].points[1].co.x += 1.0
obj("gerade").data.splines[0].use_cyclic_u = True
send()

# 3: zusätzlich kopieren (Umschalt+D) und neu anlegen
select(obj("spot"), obj("weit"), obj("ring"), obj("wuerfel"), obj("navi"), obj("referenz"), obj("skelett"), obj("knochen1"), obj("knochen2"), obj("haut"))
bpy.ops.object.duplicate()
for o in ctx.selected_objects:
    o.name = o["bge_name"] + "Kopie"
bpy.ops.object.light_add(type="POINT", location=(1, 2, 3))
ctx.object.name = "neuPunkt"
ctx.object.data.energy = 1000.0
bpy.ops.object.camera_add()
ctx.object.name = "neuKamera"
bpy.ops.curve.primitive_bezier_circle_add(radius=5.0)
ctx.object.name = "neuKreis"
bpy.ops.object.text_add()
ctx.object.name = "neuText"
ctx.object.data.name = "\u6587\u5b57"
bpy.ops.object.speaker_add()
m = obj("wuerfel").modifiers.new("Bevel", "BEVEL")
send()
"#;

fn run(script: &str, base: &std::path::Path, dir: &std::path::Path) -> Option<String> {
    let game = std::path::Path::new(scene::paths::DEFAULT_GAME_DIR);
    let exe = match std::env::var_os("BGE_BLENDER") {
        Some(p) => p.into(),
        None => bridge::blender::installations(None, Some(game)).into_iter().next()?.exe,
    };
    let boot = bridge::addon::install(base).unwrap();
    let actions = base.join("actions.py");
    std::fs::write(&actions, script).unwrap();
    let out = std::process::Command::new(exe)
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "--python"])
        .arg(&boot)
        .arg("--python")
        .arg(&actions)
        .args(["--", "--bge-package"])
        .arg(dir)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && !log.contains("Traceback") && !log.contains("nicht möglich"), "{log}");
    Some(log)
}

fn line<'a>(log: &'a str, key: &str) -> &'a str {
    log.lines().find_map(|l| l.strip_prefix(key)).unwrap_or_else(|| panic!("{key}: {log}")).trim()
}

#[test]
#[ignore]
fn blender_roundtrip_of_all_object_types() {
    let (mut map, path) = all_types("blender-objects");
    let original = map.document().write();
    let base = path.parent().unwrap().to_path_buf();
    let dir = base.join("sitzung");
    let (mut session, _) = bridge::export(&map, &[], &dir, "objekte").unwrap();
    let Some(log) = run(ACTIONS, &base, &dir) else { return };
    let plan = |map: &MapDocument, session: &bridge::Session, seq: u32| {
        let pkg = bridge::read_return(&session.return_dir().join(seq.to_string())).unwrap();
        bridge::plan(map, session, &pkg).unwrap()
    };
    let texts = |p: &bridge::Plan| p.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>();

    // Darstellung
    let types: std::collections::HashMap<String, String> = serde_json::from_str(line(&log, "BGE_TYPES")).unwrap();
    for (n, t) in [("punkt", "LIGHT"), ("sonne", "LIGHT"), ("kamera", "CAMERA"), ("offen", "CURVE"), ("wuerfel", "MESH"), ("bach", "EMPTY")] {
        assert_eq!(types[n], t, "{n}");
    }
    assert_eq!(line(&log, "BGE_SPOT"), "115.0 18.0 [0.31, 0.14, 0.0] True");
    assert_eq!(line(&log, "BGE_CAM"), "54.4322 0.1 5000.0");
    // jeder Punkt der Blender-Kurve liegt auf der GIANTS-Kurve, und sie reicht von Anfang bis Ende
    let curves: std::collections::HashMap<String, Vec<[f32; 3]>> = serde_json::from_str(line(&log, "BGE_CURVES")).unwrap();
    for n in ["offen", "ring", "gerade"] {
        let s = map.spline(map.find_by_name(n).unwrap()).unwrap();
        let poly = scene::spline::Curve::of(s, |p| p).polyline(200);
        assert!(curves[n].len() >= 3, "{n}: {:?}", curves[n]);
        for p in &curves[n] {
            let p = scene::glam::Vec3::from(*p);
            let d = poly.windows(2).map(|w| {
                let e = w[1] - w[0];
                let k = ((p - w[0]).dot(e) / e.length_squared().max(1e-12)).clamp(0.0, 1.0);
                p.distance(w[0] + e * k)
            });
            let d = d.fold(f32::MAX, f32::min);
            assert!(d < 0.01, "{n}: {p} liegt {d} m neben der Kurve");
        }
        let eps = scene::spline::edit_points(s.kind, s.is_closed(), &s.points.iter().map(|&p| p.into()).collect::<Vec<_>>());
        for e in eps {
            assert!(curves[n].iter().any(|&p| e.distance(p.into()) < 1e-3), "{n}: Edit Point {e} fehlt");
        }
    }

    assert_eq!(log.matches("BGE_PANEL").count(), 8, "{log}");
    assert!(line(&log, "BGE_PANEL offen").ends_with("True"), "Benutzerattribute in der Seitenleiste");

    // 1: unverändert
    let p = plan(&map, &session, 1);
    assert!(p.is_empty() && p.warnings.is_empty(), "{:#?} {:#?}", texts(&p), p.warnings);

    // 2: Änderungen
    let p = plan(&map, &session, 2);
    let t = texts(&p);
    for want in [
        "spot: range 18 → 25",
        "spot: color 0.31 0.14 0 → 0.62 0.28 0",
        "weit: farClip 559.864 → 600",
        "punkt: Transformation",
        "notiz: text feld01\n3.03 ha → neu",
        "offen: Benutzerattribut speed 12.50 → 30",
    ] {
        assert!(t.iter().any(|l| l == want), "{want}: {t:#?}");
    }
    assert!(t.iter().any(|l| l.starts_with("kamera: fov 54.4322 → 26.9915")), "{t:#?}");
    assert_eq!(t.iter().filter(|l| l.starts_with("Spline ")).count(), 2, "{t:#?}");
    assert_eq!(t.len(), 9, "{t:#?}");
    assert!(p.deletions.is_empty() && p.warnings.is_empty(), "{:#?}", p.warnings);
    bridge::apply(&mut map, &mut session, &p).unwrap();
    assert_eq!(map.shape_entity(1).unwrap().as_spline().unwrap().points[1], [21.0, 1.0, 80.0]);
    assert!(map.shape_entity(3).unwrap().as_spline().unwrap().is_closed());
    assert!(plan(&map, &session, 2).is_empty(), "idempotent");

    // 3: Kopien und neue Objekte
    let p = plan(&map, &session, 3);
    let t = texts(&p);
    eprintln!("{t:#?}\n{:#?}", p.warnings);
    assert_eq!(t.iter().filter(|l| l.starts_with("Neu: ")).count(), 14, "{t:#?}");
    assert!(p.warnings.iter().any(|w| w.contains("gespeichert als „__“")) && p.warnings.iter().any(|w| w.contains("SPEAKER")) && p.warnings.iter().any(|w| w.contains("Bevel")), "{:#?}", p.warnings);
    bridge::apply(&mut map, &mut session, &p).unwrap();
    assert!(plan(&map, &session, 3).is_empty(), "idempotent: {:#?}", texts(&plan(&map, &session, 3)));
    let node = |n: &str| map.find_by_name(n).unwrap_or_else(|| panic!("{n}"));
    let attrs = |n: &str| {
        let skip = ["nodeId", "name", "shapeId", "skinBindNodeIds"];
        let mut v: Vec<_> = map.attrs(node(n)).into_iter().filter(|(k, _)| !skip.contains(&k.as_str())).collect();
        v.sort();
        v
    };
    for n in ["spot", "weit", "ring", "wuerfel", "navi", "referenz", "skelett", "haut"] {
        let c = format!("{n}Kopie");
        assert_eq!(map.tag(node(&c)), map.tag(node(n)));
        assert_eq!(attrs(&c), attrs(n), "{n}");
    }
    let shape = |n: &str| map.attr(node(n), "shapeId");
    assert_eq!((shape("wuerfelKopie"), shape("hautKopie"), shape("naviKopie")), (shape("wuerfel"), shape("haut"), shape("navi")));
    assert_eq!(map.spline(node("ringKopie")).unwrap().points, map.spline(node("ring")).unwrap().points);
    let id = |n: &str| map.node_id_attr(node(n)).unwrap();
    assert_eq!(map.attr(node("hautKopie"), "skinBindNodeIds").unwrap(), format!("{} {}", id("knochen1Kopie"), id("knochen2Kopie")));
    assert_eq!(map.parent(node("hautKopie")), Some(node("skelettKopie")));
    assert_eq!(map.instance_parameters(node("wuerfelKopie")), map.instance_parameters(node("wuerfel")));

    assert_eq!(map.tag(node("neuPunkt")), "Light");
    assert_eq!(map.attr(node("neuPunkt"), "color").as_deref(), Some("1 1 1"));
    assert_eq!(map.attr(node("neuPunkt"), "range").as_deref(), Some("20"));
    let w = map.world_matrix(node("neuPunkt")).unwrap().w_axis.truncate();
    assert!(w.distance(scene::glam::Vec3::new(1.0, 3.0, -2.0)) < 1e-4, "{w}");
    assert_eq!(map.tag(node("neuKamera")), "Camera");
    // Bézierkreis (Radius 5) → geschlossene kubische Spline
    let s = map.spline(node("neuKreis")).unwrap();
    assert!(s.is_closed() && s.kind == shapes::SplineKind::Cubic);
    for p in scene::spline::Curve::of(s, |p| p).polyline(16) {
        assert!((p.length() - 5.0).abs() < 0.02, "{p}");
    }
    let text = map.shape_entity(shape("neuText").unwrap().parse().unwrap()).unwrap().as_mesh().unwrap();
    assert!(text.num_triangles() > 10);

    // Speichern, neu laden, rückgängig
    let out = base.join("neu").join("alle.i3d");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    map.save(&out).unwrap();
    let re = MapDocument::open(&out).unwrap();
    assert_eq!(re.node_count(), map.node_count());
    assert_eq!(re.shapes().unwrap().entities, map.shapes().unwrap().entities);
    assert!(map.undo() && map.undo());
    assert!(map.document().write() == original, "Undo stellt die i3d byte-identisch wieder her");
}
