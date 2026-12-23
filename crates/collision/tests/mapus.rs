//! Compares cooked attachments against the ones GE wrote into the reference map (`mapUS.i3d.shapes`, GE 10.0.14).

use std::collections::BTreeMap;

fn map_path() -> Option<std::path::PathBuf> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d.shapes");
    p.exists().then_some(p)
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

fn sections(d: &[u8]) -> Vec<(&'static str, usize)> {
    let nv = u32_at(d, 8) as usize;
    let ni = u32_at(d, 12) as usize;
    let mut v = vec![("header", 0), ("vertices", 16)];
    let mut o = 16 + 12 * nv;
    v.push(("indices", o));
    o += if nv > 65536 { 4 } else { 2 } * ni;
    o = (o + 3) & !3;
    v.push(("bvh-aabb", o));
    o += 48;
    v.push(("bvh-header", o));
    let cnt = u32_at(d, o + 12) as usize;
    let nsub = u32_at(d, o + 20) as usize;
    o += 24;
    v.push(("bvh-nodes", o));
    o += 16 * cnt;
    v.push(("subtrees", o));
    o += 20 * nsub;
    v.push(("epsilons", o));
    o += 20;
    v.push(("info-header", o));
    o += 8;
    v.push(("infos", o));
    v
}

fn section_of(d: &[u8], i: usize) -> String {
    let s = sections(d);
    let (name, start) = s.iter().rev().find(|(_, o)| *o <= i).unwrap();
    format!("{name}+{}", i - start)
}

/// Offsets of bytes GE leaves uninitialized (second byte of every edge-info entry).
fn tm_mask(d: &[u8]) -> Vec<bool> {
    let mut m = vec![false; d.len()];
    let nv = u32_at(d, 8) as usize;
    let ni = u32_at(d, 12) as usize;
    let mut o = 16 + 12 * nv + if nv > 65536 { 4 } else { 2 } * ni;
    o = (o + 3) & !3;
    o += 48;
    let cnt = u32_at(d, o + 12) as usize;
    let nsub = u32_at(d, o + 20) as usize;
    o += 24 + 16 * cnt + 20 * nsub + 20;
    let n = u32_at(d, o) as usize;
    o += 8;
    for k in 0..n {
        m[o + 8 * k + 1] = true;
    }
    m
}

#[test]
fn tm_matches_mapus() {
    let Some(p) = map_path() else { return };
    let file = shapes::ShapesFile::load(p).unwrap();
    let mut stats: BTreeMap<String, usize> = BTreeMap::new();
    let mut examples = Vec::new();
    for mesh in file.meshes() {
        for a in mesh.attachments() {
            if a.flags != 1 {
                continue;
            }
            let ours = collision::cook_triangle_mesh(&mesh.positions, &mesh.indices_u32());
            let orig = &a.data;
            let mask = tm_mask(orig);
            let first = (0..orig.len().min(ours.len())).find(|&i| !mask[i] && orig[i] != ours[i]);
            let key = match (ours.len() == orig.len(), first) {
                (true, None) => "identical".to_string(),
                (_, Some(i)) => {
                    if examples.len() < 8 {
                        examples.push(format!("{} #{} len {}/{} first diff @{i} {} orig {:02x?} ours {:02x?}", mesh.name, mesh.id, orig.len(), ours.len(), section_of(orig, i), &orig[i & !7..(i & !7) + 8], &ours[i & !7..(i & !7) + 8]));
                    }
                    format!("diff {}", section_of(orig, i).split('+').next().unwrap())
                }
                (false, None) => "length".to_string(),
            };
            *stats.entry(key).or_default() += 1;
        }
    }
    eprintln!("{stats:?}");
    for e in &examples {
        eprintln!("  {e}");
    }
    assert_eq!(stats.get("identical").copied().unwrap_or(0), 701, "{stats:?}");
}

fn f32_at(d: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

#[test]
fn cm_matches_mapus() {
    let Some(p) = map_path() else { return };
    let file = shapes::ShapesFile::load(p).unwrap();
    let (mut total, mut identical, mut margin_ok, mut verts_ok) = (0, 0, 0, 0);
    let mut field_exact = [0usize; 14];
    let mut max_rel = [0.0f64; 14];
    for mesh in file.meshes() {
        for a in mesh.attachments() {
            if a.flags != 2 {
                continue;
            }
            total += 1;
            let ours = collision::cook_convex_hull(&mesh.positions);
            let d = &a.data;
            identical += (ours == *d) as usize;
            margin_ok += (ours[8..12] == d[8..12]) as usize;
            verts_ok += (ours.len() == d.len() && ours[64..] == d[64..]) as usize;
            let vol = f32_at(d, 12).abs() as f64;
            for k in 0..14 {
                let (g, o) = (f32_at(d, 8 + 4 * k), f32_at(&ours, 8 + 4 * k));
                field_exact[k] += (g.to_bits() == o.to_bits()) as usize;
                let special = ours[8..12] != d[8..12] || (d.len() as f64) < 0.6 * ours.len() as f64;
                if g.is_finite() && k >= 1 && !special {
                    let scale = if k == 1 { vol } else if k < 5 { 1.0 } else { (f32_at(d, 28) + f32_at(d, 44) + f32_at(d, 60)) as f64 };
                    max_rel[k] = max_rel[k].max(((g - o) as f64).abs() / scale.max(1e-12));
                }
            }
        }
    }
    eprintln!("cm: {identical}/{total} identical, margin {margin_ok}, vertices {verts_ok}");
    eprintln!("   exact per field {field_exact:?}");
    eprintln!("   max err (vol rel, com abs m, inertia rel to trace) {:?}", max_rel.map(|x| format!("{x:.1e}")));
    assert!(margin_ok == total && verts_ok >= 124, "regression");
}
