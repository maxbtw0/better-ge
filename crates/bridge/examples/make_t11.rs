//! GE-Test T11: Vario 700 (samples/vario700) mit 4 Dreiecken oben auf der Haube in einem neuen grünen Material,
//! erzeugt über die Blender-Brücke (Rückpaket wie vom Add-on, nur Material-Slot der 4 Dreiecke geändert).
//!
//! `cargo run -p bridge --example make_t11` → `tests/T11_blender_material/vario700.i3d`

use std::path::Path;

use bridge::package::MaterialIn;
use glam::Vec3;
use scene::MapDocument;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let src = root.join("samples/vario700/vario700.i3d");
    let mut map = MapDocument::open(&src)?;
    let n = map.find_by_name("vario700_vis").ok_or("vario700_vis fehlt")?;
    let tmp = std::env::temp_dir().join("bge-make-t11");
    let _ = std::fs::remove_dir_all(&tmp);
    let (mut session, man) = bridge::export(&map, &[n], &tmp, "t11")?;
    let mut pkg = bridge::testing::unchanged_return(&tmp, &man);

    // rotes Fendt-Material und sein Slot
    let ids: Vec<u32> = map.attr(n, "materialIds").ok_or("materialIds")?.split(',').map(|s| s.trim().parse().unwrap()).collect();
    let (slot, red) = ids
        .iter()
        .enumerate()
        .find_map(|(i, id)| map.material(*id).filter(|m| m.name.contains("mainChassis")).map(|m| (i as u32, m.clone())))
        .ok_or("kein mainChassis-Material")?;
    let red_out = man.materials.iter().find(|m| m.material_id == red.material_id).unwrap();
    pkg.man.materials.push(MaterialIn {
        uid: "bT11green".into(),
        name: "T11_hoodGreen".into(),
        giants: true,
        shader: red_out.shader.clone(),
        variation: red_out.variation.clone(),
        params: red_out
            .params
            .iter()
            .map(|(k, v)| (k.clone(), v.split_whitespace().map(|x| x.parse::<f64>().unwrap()).collect::<Vec<_>>()))
            .map(|(k, v)| if k == "colorScale" { (k, vec![0.05, 0.8, 0.05]) } else { (k, v) })
            .chain(std::iter::once(("colorScale".to_string(), vec![0.05, 0.8, 0.05])))
            .fold(Vec::<(String, Vec<f64>)>::new(), |mut acc, p| {
                if !acc.iter().any(|a| a.0 == p.0) {
                    acc.push(p);
                }
                acc
            }),
        textures: red_out.textures.iter().map(|t| (t.slot.clone(), t.filename.clone())).collect(),
        custom_maps: red_out.custom_maps.iter().map(|t| (t.slot.clone(), t.filename.clone())).collect(),
        attrs: red_out.attrs.clone(),
        slot_name: None,
        base_color: [0.05, 0.8, 0.05, 1.0],
    });
    let obj = pkg.man.objects.iter_mut().find(|o| o.uid == format!("n{}", n.index())).unwrap();
    let new_slot = obj.materials.len() as u32;
    obj.materials.push(Some("bT11green".into()));

    // oberstes, nach oben zeigendes Chassis-Dreieck des Rumpfs (Bone 0) im vorderen Bereich + 3 nächste Nachbarn
    let raw = pkg.meshes.get_mut("s2").ok_or("Mesh s2")?;
    let base = &session.meshes["s2"];
    let tri_center = |t: usize| -> Vec3 { (0..3).map(|k| Vec3::from(raw.ret.verts[raw.ret.corner_vert[3 * t + k] as usize])).sum::<Vec3>() / 3.0 };
    let body = |t: usize| (0..3).all(|k| base.display.verts[raw.ret.corner_claim[3 * t + k].unwrap() as usize].skin[0].0 == 0);
    let up = |t: usize| {
        let p: Vec<Vec3> = (0..3).map(|k| Vec3::from(raw.ret.verts[raw.ret.corner_vert[3 * t + k] as usize])).collect();
        (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().y > 0.9
    };
    let cand: Vec<usize> = (0..raw.ret.tri_slot.len()).filter(|&t| raw.ret.tri_slot[t] == slot && body(t) && up(t) && tri_center(t).z > 1.0).collect();
    let top = *cand.iter().max_by(|a, b| tri_center(**a).y.total_cmp(&tri_center(**b).y)).ok_or("keine Kandidaten")?;
    let c0 = tri_center(top);
    let mut near = cand.clone();
    near.sort_by(|a, b| tri_center(*a).distance(c0).total_cmp(&tri_center(*b).distance(c0)));
    for &t in near.iter().take(4) {
        println!("Dreieck {t}: Mitte {:?}", tri_center(t));
        raw.ret.tri_slot[t] = new_slot;
    }

    let plan = bridge::plan(&map, &session, &pkg)?;
    for l in &plan.lines {
        println!("• {}", l.text);
    }
    for w in &plan.warnings {
        println!("! {w}");
    }
    bridge::apply(&mut map, &mut session, &plan)?;
    let out_dir = root.join("tests/T11_blender_material");
    std::fs::create_dir_all(&out_dir)?;
    let out = out_dir.join("vario700.i3d");
    map.save(&out)?;
    println!("geschrieben: {}", out.display());
    Ok(())
}
