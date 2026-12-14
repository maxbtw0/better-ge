//! Roundtrip mit dem Fendt Vario 700 (samples/vario700, Kopie aus dem Basegame).

mod common;

use bridge::package::MaterialIn;
use common::*;
use scene::MapDocument;

fn vis_mesh(map: &MapDocument) -> shapes::Mesh {
    map.shape_entity(2).unwrap().as_mesh().unwrap().clone()
}

#[test]
fn unchanged_roundtrip_of_merged_mesh_is_empty() {
    let Some(path) = vario() else { return };
    let map = MapDocument::open(&path).unwrap();
    let n = map.find_by_name("vario700_vis").unwrap();
    let dir = temp_dir("noop");
    let (session, man) = bridge::export(&map, &[n], &dir, "noop").unwrap();
    let vis = man.meshes.iter().find(|m| m.shape_id == 2).expect("Mesh von vario700_vis");
    assert_eq!(vis.skin, "merged");
    assert_eq!(vis.bones.len(), 84);
    assert!(man.nodes.iter().any(|x| x.proxy), "Bones außerhalb der Auswahl als Proxy");
    let pkg = simulate(&dir, &man);
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.lines.is_empty(), "{:#?}", plan.lines);
    assert!(plan.warnings.is_empty(), "{:#?}", plan.warnings);
    assert!(plan.is_empty());
}

#[test]
fn unchanged_roundtrip_of_whole_vehicle_is_empty() {
    let Some(path) = vario() else { return };
    let map = MapDocument::open(&path).unwrap();
    let dir = temp_dir("noop-all");
    let (session, man) = bridge::export(&map, &[], &dir, "all").unwrap();
    assert_eq!(man.nodes.iter().filter(|n| !n.proxy).count(), map.node_count());
    let pkg = simulate(&dir, &man);
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.lines.is_empty(), "{:#?}", &plan.lines[..plan.lines.len().min(20)]);
    assert!(plan.is_empty());
}

/// Ein Vertex des Merged Meshes wird in Blender (Shape-Raum) verschoben: gespeichert wird er im Raum seines Bones;
/// alle anderen Vertices bleiben bitgenau.
#[test]
fn moving_a_merged_vertex_is_stored_in_bone_space() {
    let Some(path) = vario() else { return };
    let mut map = MapDocument::open(&path).unwrap();
    let n = map.find_by_name("vario700_vis").unwrap();
    let orig = vis_mesh(&map);
    let dir = temp_dir("merged-move");
    let (mut session, man) = bridge::export(&map, &[n], &dir, "mm").unwrap();
    let mut pkg = simulate(&dir, &man);
    let raw = pkg.meshes.get_mut("s2").unwrap();
    // ein Blender-Vertex, dessen GIANTS-Vertex an einem anderen Bone als dem Shape selbst hängt
    let Some(shapes::Skin::SingleBlend(bones)) = &orig.skin else { panic!() };
    let c = (0..raw.ret.corner_claim.len()).find(|&c| bones[raw.ret.corner_claim[c].unwrap() as usize] > 0).unwrap();
    let bv = raw.ret.corner_vert[c] as usize;
    let g = raw.ret.corner_claim[c].unwrap() as usize;
    let bone = bones[g] as usize;
    raw.ret.verts[bv][1] += 0.05;
    let target = raw.ret.verts[bv];
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert_eq!(plan.lines.len(), 1, "{:#?}", plan.lines);
    assert!(plan.lines[0].text.contains("Vertices geändert"), "{:#?}", plan.lines);
    bridge::apply(&mut map, &mut session, &plan).unwrap();
    let m = vis_mesh(&map);
    let base = &session.meshes["s2"];
    let shape_pos = base.display.bone_mats[bone].transform_point3(glam::Vec3::from(m.positions[g]));
    assert!(shape_pos.abs_diff_eq(glam::Vec3::from(target), 1e-5), "{shape_pos} vs {target:?}");
    let changed: Vec<usize> = (0..orig.positions.len()).filter(|&i| m.positions[i] != orig.positions[i]).collect();
    assert!(changed.contains(&g));
    // nur die mit diesem Blender-Vertex verschweißten GIANTS-Vertices
    assert!(changed.len() <= 8, "{changed:?}");
    assert_eq!(m.indices, orig.indices);
    assert_eq!(m.subsets, orig.subsets);
    assert_ne!(m.tangents.as_ref().unwrap()[g], [0.0; 4]);
}

/// Der Nutzer-Workflow: 4 Faces der Haube bekommen in Blender ein neues Material. Danach darf sich nur das ändern:
/// ein neues Material, ein neues Subset mit den 4 Dreiecken (kopierte Vertices) und `materialIds` + 1 Eintrag.
#[test]
fn four_faces_get_a_new_material_and_nothing_else_changes() {
    let Some(path) = vario() else { return };
    let mut map = MapDocument::open(&path).unwrap();
    let n = map.find_by_name("vario700_vis").unwrap();
    let orig = vis_mesh(&map);
    let orig_ids = map.attr(n, "materialIds").unwrap();
    let dir = temp_dir("four");
    let (mut session, man) = bridge::export(&map, &[n], &dir, "four").unwrap();
    let mut pkg = simulate(&dir, &man);

    let red = man.materials.iter().find(|m| m.name.contains("FENDT_RED")).expect("rotes Material");
    pkg.man.materials.push(MaterialIn {
        uid: "bnew".into(),
        name: "hoodTestRed".into(),
        giants: true,
        shader: red.shader.clone(),
        variation: red.variation.clone(),
        params: vec![("colorScale".into(), vec![0.1, 0.8, 0.2])],
        textures: red.textures.iter().map(|t| (t.slot.clone(), t.filename.clone())).collect(),
        custom_maps: vec![],
        attrs: vec![],
        slot_name: None,
        base_color: [1.0; 4],
    });
    let obj = pkg.man.objects.iter_mut().find(|o| o.name == "vario700_vis").unwrap();
    let new_slot = obj.materials.len() as u32;
    obj.materials.push(Some("bnew".into()));
    let raw = pkg.meshes.get_mut("s2").unwrap();
    let picked: Vec<usize> = (0..raw.ret.tri_slot.len()).filter(|&t| raw.ret.tri_slot[t] == 2).take(4).collect();
    for &t in &picked {
        raw.ret.tri_slot[t] = new_slot;
    }

    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.warnings.is_empty(), "{:#?}", plan.warnings);
    assert_eq!(plan.lines.len(), 3, "{:#?}", plan.lines);
    assert!(plan.lines[0].text.starts_with("Neues Material hoodTestRed"), "{:#?}", plan.lines);
    assert!(plan.lines[1].text.contains("4 Dreiecke in neue Subsets"), "{:#?}", plan.lines);
    assert!(plan.lines[2].text.starts_with("vario700_vis: materialIds"), "{:#?}", plan.lines);
    let rev_before = map.revision();
    bridge::apply(&mut map, &mut session, &plan).unwrap();
    assert!(map.revision() > rev_before);

    let new_id = map.materials().iter().find(|m| m.name == "hoodTestRed").unwrap().material_id;
    assert_eq!(map.attr(n, "materialIds").unwrap(), format!("{orig_ids},{new_id}"));
    let m = vis_mesh(&map);
    let nv = orig.positions.len();
    assert_eq!(m.subsets.len(), orig.subsets.len() + 1);
    for (s, (a, b)) in m.subsets.iter().zip(&orig.subsets).enumerate() {
        assert_eq!((a.first_vertex, a.num_vertices, &a.uv_densities), (b.first_vertex, b.num_vertices, &b.uv_densities), "Subset {s}");
        let lost = if s == 2 { 12 } else { 0 };
        assert_eq!(a.num_indices, b.num_indices - lost, "Subset {s}");
    }
    let last = m.subsets.last().unwrap();
    assert_eq!(last.num_indices, 12);
    assert_eq!(last.first_vertex as usize, nv);
    assert_eq!(last.uv_densities, orig.subsets[2].uv_densities);
    assert_eq!(&m.positions[..nv], &orig.positions[..]);
    assert_eq!(&m.normals.as_ref().unwrap()[..nv], &orig.normals.as_ref().unwrap()[..]);
    assert_eq!(&m.tangents.as_ref().unwrap()[..nv], &orig.tangents.as_ref().unwrap()[..]);
    assert_eq!(&m.uvs[0].as_ref().unwrap()[..nv], &orig.uvs[0].as_ref().unwrap()[..]);
    assert_eq!(m.bounding_sphere, orig.bounding_sphere);
    assert_eq!(m.options, orig.options);
    // neue Vertices sind bitgenaue Kopien der alten
    let idx = m.indices_u32();
    let oidx = orig.indices_u32();
    let (Some(shapes::Skin::SingleBlend(nb)), Some(shapes::Skin::SingleBlend(ob))) = (&m.skin, &orig.skin) else { panic!("Single Blend") };
    let o_first = orig.subsets[2].first_index as usize;
    let moved: Vec<[u32; 3]> = picked
        .iter()
        .map(|_| 0)
        .enumerate()
        .map(|(k, _)| {
            // die ersten 4 Dreiecke von Subset 2 (Exportreihenfolge = Originalreihenfolge)
            let t = o_first + 3 * k;
            [oidx[t], oidx[t + 1], oidx[t + 2]]
        })
        .collect();
    let first = last.first_index as usize;
    for (k, t) in moved.iter().enumerate() {
        for c in 0..3 {
            let new_v = idx[first + 3 * k + c] as usize;
            let old_v = t[c] as usize;
            assert!(new_v >= nv);
            assert_eq!(m.positions[new_v], orig.positions[old_v]);
            assert_eq!(m.normals.as_ref().unwrap()[new_v], orig.normals.as_ref().unwrap()[old_v]);
            assert_eq!(m.tangents.as_ref().unwrap()[new_v], orig.tangents.as_ref().unwrap()[old_v]);
            assert_eq!(m.uvs[0].as_ref().unwrap()[new_v], orig.uvs[0].as_ref().unwrap()[old_v]);
            assert_eq!(nb[new_v], ob[old_v]);
        }
    }
    // die übrigen Dreiecke von Subset 2 in Originalreihenfolge
    let s2 = &m.subsets[2];
    assert_eq!(
        &idx[s2.first_index as usize..(s2.first_index + s2.num_indices) as usize],
        &oidx[o_first + 12..o_first + orig.subsets[2].num_indices as usize]
    );

    // Erneutes Senden desselben Stands ändert nichts mehr
    let again = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(again.lines.is_empty(), "{:#?}", again.lines);

    // Speichern + Neuladen: nur materialIds und das neue Material unterscheiden sich in der i3d
    let out = temp_dir("four-save").join("vario700.i3d");
    map.save(&out).unwrap();
    let a = std::fs::read_to_string(&path).unwrap_or_else(|_| String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned());
    let b = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    let a: Vec<&str> = a.lines().collect();
    let b: Vec<&str> = b.lines().collect();
    let removed: Vec<&&str> = a.iter().filter(|l| !b.contains(l)).collect();
    let added: Vec<&&str> = b.iter().filter(|l| !a.contains(l)).collect();
    assert_eq!(removed.len(), 1, "{removed:#?}");
    assert!(removed[0].contains("vario700_vis"));
    assert!(added.iter().any(|l| l.contains("hoodTestRed")), "{added:#?}");
    assert!(added.iter().any(|l| l.contains("vario700_vis") && l.contains(&format!(",{new_id}\""))), "{added:#?}");
    assert!(added.iter().all(|l| l.contains("vario700_vis") || l.contains("Material") || l.contains("CustomParameter") || l.contains("Texture") || l.contains("Normalmap") || l.contains("Glossmap") || l.contains("Custommap")), "{added:#?}");
    let re = MapDocument::open(&out).unwrap();
    assert_eq!(re.shape_entity(2).unwrap().as_mesh().unwrap(), &m);
    // alle anderen Shapes unverändert
    for e in &map.shapes().unwrap().entities {
        if e.id() != Some(2) {
            assert_eq!(re.shape_entity(e.id().unwrap()), Some(e));
        }
    }

    // Undo stellt alles wieder her
    assert!(map.undo());
    assert_eq!(vis_mesh(&map), orig);
    assert_eq!(map.attr(n, "materialIds").unwrap(), orig_ids);
    assert!(map.materials().iter().all(|m| m.name != "hoodTestRed"));
}

#[test]
fn material_slot_names_are_exported_and_renamed_from_blender() {
    let Some(path) = vario() else { return };
    let mut map = MapDocument::open(&path).unwrap();
    let n = map.find_by_name("vario700_vis").unwrap();
    let orig = vis_mesh(&map);
    assert_eq!(orig.material_slots.as_ref().unwrap()[0], "mainChassis_mat");
    let mat0: u32 = map.attr(n, "materialIds").unwrap().split(',').next().unwrap().trim().parse().unwrap();
    let dir = temp_dir("slots");
    let (mut session, man) = bridge::export(&map, &[n], &dir, "slots").unwrap();
    let out = man.materials.iter().find(|m| m.material_id == mat0).unwrap();
    assert_eq!(out.slot_name, "mainChassis_mat");
    assert!(man.materials.iter().filter(|m| m.material_id != mat0).all(|m| m.slot_name != "mainChassis_mat"));

    let mut pkg = simulate(&dir, &man);
    let uid = out.uid.clone();
    pkg.man.materials.iter_mut().find(|m| m.uid == uid).unwrap().slot_name = Some("paintedChassis_mat".into());
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    assert!(plan.warnings.is_empty(), "{:#?}", plan.warnings);
    let texts: Vec<&str> = plan.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts.len(), 2, "{texts:#?}");
    assert!(texts[0].ends_with("Slot-Name → paintedChassis_mat"), "{texts:#?}");
    assert!(texts[1].starts_with("Mesh") && texts[1].ends_with(": Slot-Namen"), "{texts:#?}");
    let before = map.shapes().unwrap().to_bytes().unwrap();
    bridge::apply(&mut map, &mut session, &plan).unwrap();
    let m = vis_mesh(&map);
    let mut want = orig.clone();
    want.material_slots.as_mut().unwrap()[0] = "paintedChassis_mat".into();
    assert_eq!(m, want, "nur der Slot-Name ändert sich");
    assert!(bridge::plan(&map, &session, &pkg).unwrap().lines.is_empty(), "idempotent");
    assert!(map.undo());
    assert_eq!(map.shapes().unwrap().to_bytes().unwrap(), before, "Undo byte-identisch");
}

#[test]
fn new_subsets_get_the_slot_name_of_their_material() {
    let Some(path) = vario() else { return };
    let mut map = MapDocument::open(&path).unwrap();
    let n = map.find_by_name("vario700_vis").unwrap();
    let orig = vis_mesh(&map);
    let dir = temp_dir("slots-new");
    let (mut session, man) = bridge::export(&map, &[n], &dir, "slots-new").unwrap();
    let mut pkg = simulate(&dir, &man);
    let red = man.materials.iter().find(|m| m.name.contains("FENDT_RED")).expect("rotes Material");
    pkg.man.materials.push(MaterialIn {
        uid: "bslot".into(),
        name: "hoodSlot".into(),
        giants: true,
        shader: red.shader.clone(),
        variation: red.variation.clone(),
        textures: red.textures.iter().map(|t| (t.slot.clone(), t.filename.clone())).collect(),
        slot_name: Some("hood_mat".into()),
        base_color: [1.0; 4],
        ..Default::default()
    });
    let obj = pkg.man.objects.iter_mut().find(|o| o.name == "vario700_vis").unwrap();
    let new_slot = obj.materials.len() as u32;
    obj.materials.push(Some("bslot".into()));
    let raw = pkg.meshes.get_mut("s2").unwrap();
    let picked: Vec<usize> = (0..raw.ret.tri_slot.len()).filter(|&t| raw.ret.tri_slot[t] == 2).take(4).collect();
    for &t in &picked {
        raw.ret.tri_slot[t] = new_slot;
    }
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    bridge::apply(&mut map, &mut session, &plan).unwrap();
    let slots = vis_mesh(&map).material_slots.unwrap();
    assert_eq!(slots.len(), orig.subsets.len() + 1);
    assert_eq!(&slots[..orig.subsets.len()], &orig.material_slots.unwrap()[..], "bestehende Subsets unverändert");
    assert_eq!(slots.last().unwrap(), "hood_mat");
}

/// Neues Blender-Material mit denselben Eigenschaften wie ein vorhandenes (anderer Name): nur mit der Add-on-Option
/// „Identische Materialien zusammenfassen“ wird es zusammengefasst.
fn duplicate_red(merge: bool) -> (MapDocument, u32, String) {
    let path = vario().unwrap();
    let mut map = MapDocument::open(&path).unwrap();
    let n = map.find_by_name("vario700_vis").unwrap();
    let dir = temp_dir(if merge { "merge-on" } else { "merge-off" });
    let (mut session, man) = bridge::export(&map, &[n], &dir, "merge").unwrap();
    let mut pkg = simulate(&dir, &man);
    pkg.man.merge_materials = merge;
    let red = man.materials.iter().find(|m| m.name.contains("FENDT_RED")).expect("rotes Material");
    let red_id = red.material_id;
    let mut dup = bridge::testing::material_in(red);
    dup.uid = "bdup".into();
    dup.name = "redDuplicate".into();
    pkg.man.materials.push(dup);
    let obj = pkg.man.objects.iter_mut().find(|o| o.name == "vario700_vis").unwrap();
    let new_slot = obj.materials.len() as u32;
    obj.materials.push(Some("bdup".into()));
    let raw = pkg.meshes.get_mut("s2").unwrap();
    let picked: Vec<usize> = (0..raw.ret.tri_slot.len()).filter(|&t| raw.ret.tri_slot[t] == 2).take(4).collect();
    for &t in &picked {
        raw.ret.tri_slot[t] = new_slot;
    }
    let plan = bridge::plan(&map, &session, &pkg).unwrap();
    let a = bridge::apply(&mut map, &mut session, &plan).unwrap();
    let ids = map.attr(n, "materialIds").unwrap();
    (map, red_id, format!("{ids}|{}", a.merged.join(";")))
}

#[test]
fn identical_new_material_is_merged_only_on_request() {
    if vario().is_none() {
        return;
    }
    let (map, red, out) = duplicate_red(false);
    assert!(map.materials().iter().any(|m| m.name == "redDuplicate"), "{out}");
    assert!(out.ends_with('|'), "ohne Option nichts zusammengefasst: {out}");

    let (mut map, red2, out) = duplicate_red(true);
    assert_eq!(red, red2);
    assert!(!map.materials().iter().any(|m| m.name == "redDuplicate"), "{out}");
    let (ids, log) = out.split_once('|').unwrap();
    assert!(ids.ends_with(&format!(",{red}")), "{ids}");
    assert!(log.contains("redDuplicate") && log.contains("zusammengefasst"), "{log}");
    assert!(map.undo());
    assert!(!map.can_undo(), "Übernehmen inkl. Zusammenfassen ist ein Schritt");
}
