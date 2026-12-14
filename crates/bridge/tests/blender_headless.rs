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
