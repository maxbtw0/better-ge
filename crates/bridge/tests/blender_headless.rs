//! Echter Roundtrip mit Blender im Hintergrundmodus (`cargo test -p bridge -- --ignored`): Paket exportieren, mit
//! dem eingebetteten Add-on in Blender öffnen, unverändert zurückschicken (leerer Plan), dann 4 Faces ein neues
//! Material geben (genau 3 Änderungen).

mod common;

use std::process::Command;

use common::*;
use scene::MapDocument;

const ACTIONS: &str = r#"
import bpy
import better_ge_bridge as bge

ctx = bpy.context
seq, d, n_obj, n_mesh = bge.collect.send(ctx)
print("BGE_SENT", seq, n_obj, n_mesh)
ob = next(o for o in bpy.data.objects if o.get("bge_name") == "vario700_vis")
me = ob.data
# Armature-Vorschau: Kabine anheben verformt das Merged Mesh, zurücksetzen
mod = next(m for m in ob.modifiers if m.type == "ARMATURE")
print("BGE_BONES", len(mod.object.data.bones))
cabin = next(o for o in bpy.data.objects if o.get("bge_name") == "cabin" and not o.get("bge_proxy"))
gi = ob.vertex_groups["cabin"].index
vi = next(v.index for v in me.vertices if any(g.group == gi and g.weight > 0.5 for g in v.groups))
def evaluated(i):
    dg = bpy.context.evaluated_depsgraph_get()
    return ob.evaluated_get(dg).to_mesh().vertices[i].co.copy()
before = evaluated(vi)
cabin.location.y += 1.0
bpy.context.view_layer.update()
after = evaluated(vi)
print("BGE_DEFORM", round((after - before).length, 4))
cabin.location.y -= 1.0
bpy.context.view_layer.update()
src = next(m for m in bpy.data.materials if "FENDT_RED" in m.get("bge_name", ""))
new = src.copy()
new.name = "hoodTestRed"
new["ge_p_colorScale"] = [0.1, 0.8, 0.2]
me.materials.append(new)
slot = len(me.materials) - 1
polys = [p for p in me.polygons if p.material_index == 2][:4]
for p in polys:
    p.material_index = slot
me.update()
seq, d, n_obj, n_mesh = bge.collect.send(ctx)
print("BGE_SENT", seq, n_obj, n_mesh)
"#;

const EDITS: &str = r#"
import bpy
import better_ge_bridge as bge

def obj(name):
    return next(o for o in bpy.data.objects if o.get("bge_name") == name and not o.get("bge_proxy"))

# 1. Vertex verschieben (einfaches Mesh)
belt = obj("beltEngine")
belt.data.vertices[0].co.x += 0.01
# 2. Attribut + 8. Transformation
cabin = obj("cabin")
cabin["ge_clipDistance"] = 123.0
cabin.location.z += 0.1
bpy.context.view_layer.update()
# 3. Umbenennen
obj("fanEngine").name = "fanEngineRenamed"
# 4. Umhängen (wie Strg+P: Weltlage bleibt über die Parent-Inverse)
fuel = obj("exactFillRootNodeFuel")
mw = fuel.matrix_world.copy()
fuel.parent = cabin
fuel.matrix_parent_inverse = cabin.matrix_world.inverted()
fuel.matrix_world = mw
bpy.context.view_layer.update()
# 5. Löschen
bpy.data.objects.remove(obj("colPart02"))
# 6. Neues Objekt
bpy.ops.mesh.primitive_cube_add(size=0.5, location=(0.0, 0.0, 3.0))
bpy.context.active_object.name = "newCube"
# 7. Gewichte ändern (gewichteter Skin)
hoses = next(o for o in bpy.data.objects if o.type == "MESH" and o.data.get("bge_shape_id") == 71 and not o.get("bge_proxy"))
v = hoses.data.vertices[0]
g0 = v.groups[0].group
hoses.vertex_groups[g0].add([0], 0.5, "REPLACE")
other = (g0 + 1) % len(hoses.vertex_groups)
hoses.vertex_groups[other].add([0], 0.5, "REPLACE")
# 9. Material-Slot-Name umbenennen
chassis = next(m for m in bpy.data.materials if m.get("ge_slot") == "mainChassis_mat")
chassis["ge_slot"] = "T_chassis_mat"
print("BGE_SLOTS", sorted({m["ge_slot"] for m in bpy.data.materials if m.get("ge_slot")}))
bpy.context.view_layer.update()
seq, d, n_obj, n_mesh = bge.collect.send(bpy.context)
print("BGE_SENT", seq, n_obj, n_mesh)
"#;

fn run_blender(base: &std::path::Path, dir: &std::path::Path, script: &str) -> String {
    let game = scene::paths::DEFAULT_GAME_DIR;
    let inst = bridge::blender::installations(None, Some(std::path::Path::new(game))).into_iter().next().expect("Blender");
    let boot = bridge::addon::install(base).unwrap();
    let actions = base.join("actions.py");
    std::fs::write(&actions, script).unwrap();
    let out = Command::new(&inst.exe)
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "--python"])
        .arg(&boot)
        .arg("--python")
        .arg(&actions)
        .arg("--")
        .arg("--bge-package")
        .arg(dir)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{log}");
    assert!(!log.contains("Traceback"), "{log}");
    log
}

fn have_blender() -> bool {
    !bridge::blender::installations(None, Some(std::path::Path::new(scene::paths::DEFAULT_GAME_DIR))).is_empty()
}

/// Viele Bearbeitungen auf einmal; Undo stellt die i3d byte-identisch wieder her.
#[test]
#[ignore]
fn blender_edits_vario() {
    let Some(path) = vario() else { return };
    if !have_blender() {
        return;
    }
    let mut map = MapDocument::open(&path).unwrap();
    let base = temp_dir("blender-edits");
    let dir = base.join("session");
    let (mut session, _man) = bridge::export(&map, &[], &dir, "edits").unwrap();
    let log = run_blender(&base, &dir, EDITS);
    assert_eq!(log.matches("BGE_SENT").count(), 1, "{log}");
    let pkg = bridge::read_return(&session.return_dir().join("1")).unwrap();
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    let text: Vec<&str> = plan.lines.iter().map(|l| l.text.as_str()).collect();
    eprintln!("{text:#?}\n{:#?}", plan.warnings);
    let has = |s: &str| text.iter().any(|t| t.contains(s));
    assert!(has("Mesh beltEngineShape (shapeId 61)"), "{text:#?}");
    assert!(has("cabin: clipDistance 300 → 123"), "{text:#?}");
    assert!(has("cabin: Transformation"), "{text:#?}");
    assert!(has("fanEngine: umbenannt in fanEngineRenamed"), "{text:#?}");
    assert!(has("exactFillRootNodeFuel: verschoben unter cabin"), "{text:#?}");
    assert!(has("Neu: Shape newCube"), "{text:#?}");
    assert!(has("Mesh hosesShape"), "{text:#?}");
    assert!(has("Slot-Name → T_chassis_mat"), "{text:#?}");
    assert!(has("Mesh MergedMesh1 (shapeId 2): Slot-Namen"), "{text:#?}");
    assert_eq!(plan.deletions.len(), 1, "{:#?}", plan.deletions);
    assert_eq!(plan.deletions[0].label, "Löschen: colPart02");
    // nichts sonst
    assert!(text.len() <= 13, "{text:#?}");

    let before_bytes = std::fs::read(&path).unwrap();
    let fuel_world = map.world_matrix(map.find_by_name("exactFillRootNodeFuel").unwrap()).unwrap();
    let belt0 = map.shape_entity(61).unwrap().as_mesh().unwrap().positions.clone();
    bridge::apply(&mut map, &mut session, &plan).unwrap();
    let cabin = map.find_by_name("cabin").unwrap();
    assert_eq!(map.attr(cabin, "clipDistance").as_deref(), Some("123"));
    assert!(map.find_by_name("fanEngineRenamed").is_some());
    assert!(map.find_by_name("colPart02").is_none());
    let fuel = map.find_by_name("exactFillRootNodeFuel").unwrap();
    assert_eq!(map.parent(fuel), Some(cabin));
    // Weltlage bleibt (Kabine wurde um 0,1 angehoben, die Parent-Inverse hält das Objekt an Ort und Stelle)
    let w = map.world_matrix(fuel).unwrap();
    assert!(w.abs_diff_eq(fuel_world, 1e-3), "{w} vs {fuel_world}");
    let belt = map.shape_entity(61).unwrap().as_mesh().unwrap();
    let moved = belt.positions.iter().zip(&belt0).filter(|(a, b)| a != b).count();
    assert!((1..=8).contains(&moved), "verschobene GIANTS-Vertices: {moved}");
    let cube = map.find_by_name("newCube").unwrap();
    let cube_shape: u32 = map.attr(cube, "shapeId").unwrap().parse().unwrap();
    let cm = map.shape_entity(cube_shape).unwrap().as_mesh().unwrap().clone();
    assert_eq!(cm.num_triangles(), 12);
    let hoses = map.shape_entity(71).unwrap().as_mesh().unwrap();
    let Some(shapes::Skin::Weighted { weights, .. }) = &hoses.skin else { panic!("weighted") };
    assert!((weights[0][0] - 0.5).abs() < 1e-6 && (weights[0][1] - 0.5).abs() < 1e-6, "{:?}", weights[0]);
    assert_eq!(map.material_slot_name(2, 0), Some("T_chassis_mat"));
    assert_eq!(map.material_slot_name(7, 0), Some("interiorChassis_mat"), "andere Slots bleiben");

    // Speichern + Neuladen
    let out = temp_dir("blender-edits-save").join("vario700.i3d");
    map.save(&out).unwrap();
    let re = MapDocument::open(&out).unwrap();
    assert!(re.find_by_name("newCube").is_some());
    assert_eq!(re.shape_entity(cube_shape).unwrap().as_mesh().unwrap(), &cm);

    // Undo: i3d wieder byte-identisch, Shapes wie vorher
    assert!(map.undo());
    let out2 = temp_dir("blender-edits-undo").join("vario700.i3d");
    map.save(&out2).unwrap();
    assert!(std::fs::read(&out2).unwrap() == before_bytes, "i3d nach Undo nicht byte-identisch");
    let orig = MapDocument::open(&path).unwrap();
    let back = MapDocument::open(&out2).unwrap();
    assert_eq!(back.shapes().unwrap().entities, orig.shapes().unwrap().entities);
}

#[test]
#[ignore]
fn blender_roundtrip_vario() {
    let Some(path) = vario() else { return };
    let game = scene::paths::DEFAULT_GAME_DIR;
    let Some(inst) = bridge::blender::installations(None, Some(std::path::Path::new(game))).into_iter().next() else {
        eprintln!("kein Blender gefunden – übersprungen");
        return;
    };
    eprintln!("Blender {} ({})", inst.version_string(), inst.exe.display());
    let mut map = MapDocument::open(&path).unwrap();
    let base = temp_dir("blender");
    let dir = base.join("session");
    let (mut session, man) = bridge::export(&map, &[], &dir, "headless").unwrap();
    let boot = bridge::addon::install(&base).unwrap();
    let actions = base.join("actions.py");
    std::fs::write(&actions, ACTIONS).unwrap();
    let t = std::time::Instant::now();
    let out = Command::new(&inst.exe)
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "--python"])
        .arg(&boot)
        .arg("--python")
        .arg(&actions)
        .arg("--")
        .arg("--bge-package")
        .arg(&dir)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    eprintln!("Blender: {:.1} s", t.elapsed().as_secs_f64());
    assert!(out.status.success(), "{log}");
    assert_eq!(log.matches("BGE_SENT").count(), 2, "{log}");
    assert!(log.contains("BGE_BONES 84"), "{log}");
    assert!(log.contains("BGE_DEFORM 1.0"), "Kabinen-Bone verformt das Mesh nicht: {log}");
    assert!(!log.contains("Traceback"), "{log}");

    // 1: unverändert
    let pkg = bridge::read_return(&session.return_dir().join("1")).unwrap();
    assert_eq!(pkg.man.objects.len(), man.nodes.iter().filter(|n| !n.proxy).count());
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.lines.is_empty(), "{:#?}", &plan.lines[..plan.lines.len().min(30)]);
    assert!(plan.warnings.is_empty(), "{:#?}", plan.warnings);

    // 2: vier Faces mit neuem Material
    let pkg = bridge::read_return(&session.return_dir().join("2")).unwrap();
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.warnings.is_empty(), "{:#?}", plan.warnings);
    assert_eq!(plan.lines.len(), 3, "{:#?}", plan.lines);
    assert!(plan.lines.iter().any(|l| l.text.starts_with("Neues Material hoodTestRed")), "{:#?}", plan.lines);
    assert!(plan.lines.iter().any(|l| l.text.contains("4 Dreiecke in neue Subsets")), "{:#?}", plan.lines);
    let orig = map.shape_entity(2).unwrap().as_mesh().unwrap().clone();
    bridge::apply(&mut map, &mut session, &plan).unwrap();
    let m = map.shape_entity(2).unwrap().as_mesh().unwrap();
    assert_eq!(m.subsets.len(), orig.subsets.len() + 1);
    assert_eq!(m.subsets.last().unwrap().num_indices, 12);
    assert_eq!(&m.positions[..orig.positions.len()], &orig.positions[..]);
    let mat = map.materials().iter().find(|x| x.name == "hoodTestRed").unwrap();
    assert!(mat.custom_parameters.iter().any(|(k, v)| k == "colorScale" && v == "0.1 0.8 0.2"), "{:?}", mat.custom_parameters);
}
