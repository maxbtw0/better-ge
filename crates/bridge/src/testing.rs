//! Simuliertes Blender (Tests, Testmaps): liest ein exportiertes Paket und erzeugt das Rückpaket, das das Add-on
//! ohne Änderungen schicken würde (Rotation über f32-Radiant wie in Blender).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::apply::{RawMesh, ReturnPackage};
use crate::merge::Returned;
use crate::package::*;

fn blender_rot(deg: [f32; 3]) -> [f32; 3] {
    deg.map(|d| (d.to_radians() as f64).to_degrees() as f32)
}

/// Rückpaket ohne Änderungen.
pub fn unchanged_return(dir: &Path, man: &Manifest) -> ReturnPackage {
    let mut objects = Vec::new();
    for n in &man.nodes {
        if n.proxy {
            continue;
        }
        let rot = blender_rot(n.rotation);
        let t = scene::Transform {
            translation: glam::Vec3::from(n.translation),
            rotation_deg: glam::Vec3::from(rot),
            scale: glam::Vec3::from(n.scale),
        };
        let attrs: BTreeMap<String, serde_json::Value> = n.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect();
        objects.push(ObjectIn {
            uid: n.uid.clone(),
            sources: Vec::new(),
            curve: n.curve.clone(),
            user_attrs: Some(n.user_attrs.iter().map(|(k, t, v)| (k.clone(), t.clone(), v.clone().into())).collect()),
            tag: n.tag.clone(),
            name: n.name.clone(),
            parent: n.parent.clone(),
            matrix: t.matrix().to_cols_array(),
            translation: n.translation,
            rotation: rot,
            scale: n.scale,
            attrs,
            mesh: n.mesh.clone(),
            materials: {
                let subsets = n.mesh.as_ref().and_then(|m| man.meshes.iter().find(|x| &x.uid == m)).map_or(0, |m| m.num_subsets as usize);
                let mut v: Vec<Option<String>> = n.materials.iter().cloned().map(Some).collect();
                while v.len() < subsets {
                    v.push(v.last().cloned().flatten());
                }
                v
            },
        });
    }
    let mut meshes = HashMap::new();
    let mut mesh_ins = Vec::new();
    for mo in &man.meshes {
        let bytes = std::fs::read(dir.join(&mo.file)).unwrap();
        let r = BinReader { bytes: &bytes, sections: &mo.sections };
        let verts = r.f32s::<3>("verts").unwrap().unwrap();
        let cv: Vec<u32> = r.i32_1("corner_vert").unwrap().unwrap().into_iter().map(|v| v as u32).collect();
        let vid = r.i32_1("corner_vid").unwrap().unwrap();
        let slots: Vec<u32> = r.i32_1("tri_subset").unwrap().unwrap().into_iter().map(|v| v as u32).collect();
        let uvs: [Option<Vec<[f32; 2]>>; 4] = std::array::from_fn(|k| r.f32s::<2>(&format!("corner_uv{k}")).unwrap());
        let uv_names: Vec<String> = (0..4).filter(|k| uvs[*k].is_some()).map(|k| format!("UV{k}")).collect();
        let mut groups = vec![Vec::new(); verts.len()];
        if let (Some(w), Some(b)) = (r.f32s::<4>("vert_weights").unwrap(), r.raw_i32x4("vert_bones")) {
            for (v, (bb, ww)) in b.iter().zip(&w).enumerate() {
                for k in 0..4 {
                    if bb[k] >= 0 && ww[k] > 0.0 {
                        groups[v].push((bb[k] as u32, ww[k]));
                    }
                }
            }
        }
        let info = MeshIn {
            uid: mo.uid.clone(),
            sources: Vec::new(),
            name: mo.name.clone(),
            file: mo.file.clone(),
            num_verts: verts.len() as u32,
            num_tris: slots.len() as u32,
            uv_names,
            has_color: mo.has_color,
            has_generic: mo.has_generic,
            groups: mo.bones.iter().map(|b| (b.name.clone(), b.node.clone())).collect(),
            sections: Vec::new(),
        };
        let ret = Returned {
            verts,
            vert_skin: Vec::new(),
            corner_vert: cv,
            corner_claim: vid.into_iter().map(|v| (v > 0).then(|| v as u32 - 1)).collect(),
            corner_normal: r.f32s::<3>("corner_normal").unwrap(),
            normal_same: Vec::new(),
            corner_uv: uvs,
            corner_color: r.f32s::<4>("corner_color").unwrap(),
            corner_generic: r.f32_1("corner_generic").unwrap(),
            tri_slot: slots,
            skin_known: false,
        };
        mesh_ins.push(info.clone());
        meshes.insert(mo.uid.clone(), RawMesh { info, ret, groups });
    }
    let curves = man
        .curves
        .iter()
        .map(|c| CurveIn {
            uid: c.uid.clone(),
            name: c.name.clone(),
            kind: c.kind.clone(),
            closed: c.closed,
            points: c.points.clone(),
            ..Default::default()
        })
        .collect();
    let used: std::collections::HashSet<&str> = objects.iter().flat_map(|o| o.materials.iter().flatten().map(|s| s.as_str())).collect();
    let materials = man
        .materials
        .iter()
        .filter(|m| used.contains(m.uid.as_str()))
        .map(material_in)
        .collect();
    ReturnPackage {
        man: ReturnManifest {
            format: FORMAT,
            session: man.session.clone(),
            seq: 1,
            objects,
            meshes: mesh_ins,
            curves,
            materials,
            warnings: Vec::new(),
            merge_materials: false,
        },
        meshes,
    }
}

pub trait RawI32x4 {
    fn raw_i32x4(&self, name: &str) -> Option<Vec<[i32; 4]>>;
}

impl RawI32x4 for BinReader<'_> {
    fn raw_i32x4(&self, name: &str) -> Option<Vec<[i32; 4]>> {
        let s = self.sections.iter().find(|s| s.name == name)?;
        let d = &self.bytes[s.offset as usize..s.offset as usize + s.count as usize * 16];
        Some(d.chunks_exact(16).map(|c| std::array::from_fn(|k| i32::from_le_bytes(c[4 * k..4 * k + 4].try_into().unwrap()))).collect())
    }
}

/// Material, wie es das Add-on unverändert zurückschickt.
pub fn material_in(m: &MaterialOut) -> MaterialIn {
    MaterialIn {
        uid: m.uid.clone(),
        name: m.name.clone(),
        giants: true,
        shader: m.shader.clone(),
        variation: m.variation.clone(),
        params: m.params.iter().map(|(k, v)| (k.clone(), v.split_whitespace().map(|x| x.parse::<f32>().unwrap() as f64).collect())).collect(),
        textures: m.textures.iter().map(|t| (t.slot.clone(), t.filename.clone())).collect(),
        custom_maps: m.custom_maps.iter().map(|t| (t.slot.clone(), t.filename.clone())).collect(),
        attrs: m.attrs.clone(),
        slot_name: Some(m.slot_name.clone()),
        base_color: [1.0; 4],
    }
}
