//! FBX (ab 7.x binär und als Text, auch ältere) und OBJ/MTL über `ufbx`.

use std::collections::HashMap;
use std::path::Path;

use glam::{Mat4, Vec3};
use ufbx::{CoordinateAxes, ElementType, LightType, LoadOpts, MaterialMap, PropFlags, PropType};

use crate::*;

fn v3(v: ufbx::Vec3) -> Vec3 {
    Vec3::new(v.x as f32, v.y as f32, v.z as f32)
}

fn matrix(m: &ufbx::Matrix) -> Mat4 {
    let f = |v: f64| v as f32;
    Mat4::from_cols_array(&[
        f(m.m00), f(m.m10), f(m.m20), 0.0, //
        f(m.m01), f(m.m11), f(m.m21), 0.0, //
        f(m.m02), f(m.m12), f(m.m22), 0.0, //
        f(m.m03), f(m.m13), f(m.m23), 1.0,
    ])
}

pub fn read(path: &Path, obj: bool) -> Result<Model> {
    let bytes = std::fs::read(path).map_err(|source| ImportError::Io { path: path.to_path_buf(), source })?;
    let name = path.to_string_lossy();
    let mut opts = LoadOpts {
        filename: ufbx::StringOpt::Ref(&name),
        ignore_animation: true,
        evaluate_skinning: true,
        clean_skin_weights: true,
        use_blender_pbr_material: true,
        normalize_normals: true,
        // Nur die MTL neben der OBJ. Bei FBX wären es Geometrie-Caches.
        load_external_files: obj,
        ignore_missing_external_files: true,
        obj_search_mtl_by_filename: true,
        geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        space_conversion: ufbx::SpaceConversion::ModifyGeometry,
        node_depth_limit: 512,
        ..Default::default()
    };
    if !obj {
        opts.target_axes = CoordinateAxes::right_handed_y_up();
        opts.target_light_axes = CoordinateAxes::right_handed_y_up();
        opts.target_camera_axes = CoordinateAxes::right_handed_y_up();
        opts.target_unit_meters = 1.0;
    }
    let scene = ufbx::load_memory(&bytes, opts).map_err(|e| ImportError::Invalid(format!("{}: {}", path.display(), &*e.description)))?;

    let mut model = Model::default();
    if !scene.anim_curves.is_empty() {
        model.warn("Animationen werden nicht übernommen");
    }
    let mut images: HashMap<String, usize> = HashMap::new();
    for m in &scene.materials {
        let m = material(m, path, &mut model, &mut images);
        model.materials.push(m);
    }
    // Mesh und Node (nur bei Skinning in Weltkoordinaten verschieden) → Mesh im Modell
    let mut meshes: HashMap<(u32, Option<u32>), Option<usize>> = HashMap::new();
    for n in &scene.nodes {
        let mut out = Node {
            name: n.element.name.to_string(),
            local: matrix(&n.node_to_parent),
            children: n.children.iter().map(|c| c.element.typed_id as usize).collect(),
            hidden: !n.visible,
            bone: n.bone.is_some(),
            attributes: attributes(n),
            ..Default::default()
        };
        if let Some(lod) = scene.lod_groups.iter().find(|l| n.attrib_type == ElementType::LodGroup && l.element.instances.iter().any(|i| i.element.element_id == n.element.element_id)) {
            out.lod = Some(lod_distances(lod, out.children.len(), scene.settings.original_unit_meters as f32));
        }
        if let Some(mesh) = &n.mesh {
            let world = !mesh.skin_deformers.is_empty() && !mesh.skinned_is_local;
            let key = (mesh.element.typed_id, world.then_some(n.element.typed_id));
            if !mesh.skin_deformers.is_empty() {
                model.warn("Skinning wird nicht übernommen, Figuren kommen in ihrer Ausgangspose");
            }
            if mesh.num_line_faces + mesh.num_point_faces > 0 {
                model.warn("Punkte und Linien werden nicht übernommen");
            }
            if !mesh.blend_deformers.is_empty() {
                model.warn("Formschlüssel (Morph Targets) stehen in ihrer Ausgangsstellung");
            }
            let id = *meshes.entry(key).or_insert_with(|| {
                let m = convert(mesh, world.then(|| matrix(&n.node_to_world)));
                (!m.tri_slot.is_empty()).then(|| {
                    model.meshes.push(m);
                    model.meshes.len() - 1
                })
            });
            if let Some(id) = id {
                let own = if n.materials.is_empty() { &mesh.materials } else { &n.materials };
                out.content = Content::Mesh { mesh: id, materials: own.iter().map(|m| Some(m.element.typed_id as usize)).collect() };
            }
        } else if let Some(l) = &n.light {
            let kind = match l.type_ {
                LightType::Directional => "directional",
                LightType::Spot => "spot",
                _ => "point",
            };
            out.content = Content::Light(Light { kind, color: v3(l.color).to_array(), range: None, cone: l.outer_angle as f32 });
        } else if let Some(c) = &n.camera {
            out.content = Content::Camera {
                fov: c.field_of_view_deg.y as f32,
                near: c.near_plane as f32,
                far: c.far_plane as f32,
                orthographic: (c.projection_mode == ufbx::ProjectionMode::Orthographic).then_some(c.orthographic_size.y as f32),
            };
        } else if matches!(n.attrib_type, ElementType::NurbsSurface | ElementType::NurbsCurve | ElementType::LineCurve) {
            model.warn("Kurven und NURBS werden nicht übernommen");
        }
        model.nodes.push(out);
    }
    // Der Wurzelknoten ist nur ein Behälter. Steckt dort eine Umrechnung, geht sie auf seine Kinder über.
    let root = scene.root_node.element.typed_id as usize;
    let top = model.nodes[root].local;
    model.roots = model.nodes[root].children.clone();
    if !top.abs_diff_eq(Mat4::IDENTITY, 1e-7) {
        for &r in &model.roots {
            model.nodes[r].local = top * model.nodes[r].local;
        }
    }
    Ok(model)
}

/// `world`: Weltmatrix des Nodes, wenn die Punkte in Weltkoordinaten vorliegen.
fn convert(mesh: &ufbx::Mesh, world: Option<Mat4>) -> Mesh {
    let skinned = !mesh.skin_deformers.is_empty();
    let (position, normal) = if skinned { (&mesh.skinned_position, &mesh.skinned_normal) } else { (&mesh.vertex_position, &mesh.vertex_normal) };
    let back = world.filter(|w| w.determinant().abs() > 1e-20).map(|w| w.inverse());
    let mut out = Mesh { name: mesh.element.name.to_string(), ..Default::default() };
    out.positions = position.values.iter().map(|&p| back.map_or(v3(p), |m| m.transform_point3(v3(p)))).collect();
    let sets = &mesh.uv_sets;
    let mut normals = Vec::new();
    let mut colors = Vec::new();
    let mut uvs: [Vec<[f32; 2]>; 4] = Default::default();
    let mut tris = Vec::new();
    for (f, &face) in mesh.faces.iter().enumerate() {
        if face.num_indices < 3 || mesh.face_hole.get(f).copied().unwrap_or(false) {
            continue;
        }
        tris.clear();
        let count = ufbx::triangulate_face_vec(&mut tris, mesh, face) as usize;
        let slot = mesh.face_material.get(f).copied().unwrap_or(0);
        for t in tris[..count * 3].chunks_exact(3) {
            let v = [t[0], t[1], t[2]].map(|c| position.indices[c as usize]);
            if v[0] == v[1] || v[1] == v[2] || v[0] == v[2] || v.iter().any(|&v| v as usize >= out.positions.len()) {
                continue;
            }
            out.tri_slot.push(slot);
            out.corners.extend(v);
            for &c in t {
                let c = c as usize;
                if normal.exists {
                    let n = v3(normal[c]);
                    normals.push(world.filter(|_| back.is_some()).map_or(n, |w| w.transpose().transform_vector3(n).normalize_or_zero()));
                }
                if mesh.vertex_color.exists {
                    let v = mesh.vertex_color[c];
                    colors.push([v.x as f32, v.y as f32, v.z as f32, v.w as f32]);
                }
                for (set, out) in sets.iter().zip(&mut uvs) {
                    let uv = set.vertex_uv[c];
                    out.push([uv.x as f32, uv.y as f32]);
                }
            }
        }
    }
    out.normals = normal.exists.then_some(normals);
    out.colors = mesh.vertex_color.exists.then_some(colors);
    for (k, set) in uvs.into_iter().enumerate().take(sets.len()) {
        out.uvs[k] = Some(set);
    }
    out
}

/// `unit`: Einheit der Datei in Metern, ufbx rechnet die Abstände nicht um.
fn lod_distances(lod: &ufbx::LodGroup, children: usize, unit: f32) -> Vec<f32> {
    let given: Vec<f32> = lod.lod_levels.iter().skip(1).map(|l| l.distance as f32 * unit).collect();
    let usable = !lod.relative_distances && given.len() + 1 >= children && given.first().is_some_and(|d| *d > 0.0) && given.windows(2).all(|w| w[0] < w[1]);
    let given = if usable { given } else { (0..).map(|i| 40.0 * (1 << i) as f32).take(children.saturating_sub(1).min(16)).collect() };
    std::iter::once(0.0).chain(given).take(children.max(1)).collect()
}

fn attributes(n: &ufbx::Node) -> Vec<(String, &'static str, String)> {
    n.element
        .props
        .props
        .iter()
        .filter(|p| p.flags.has_any(PropFlags::USER_DEFINED))
        .filter_map(|p| {
            let (kind, value) = match p.type_ {
                PropType::Boolean => ("boolean", (p.value_int != 0).to_string()),
                PropType::Integer => ("integer", p.value_int.to_string()),
                PropType::Number | PropType::Distance => ("float", (p.value_vec4.x as f32).to_string()),
                PropType::String => ("string", p.value_str.to_string()),
                _ => return None,
            };
            Some((p.name.to_string(), kind, value))
        })
        .collect()
}

/// Rauheit aus dem Glanzexponenten einer MTL (`Ns` 0..1000), Umrechnung wie in Blender. `Pr` nennt sie direkt.
fn exponent_roughness(m: &ufbx::Material) -> Option<f32> {
    let prop = |name: &str| m.element.props.props.iter().find(|p| &*p.name == name).map(|p| p.value_vec4.x as f32);
    prop("Pr").or_else(|| prop("Ns").map(|ns| 1.0 - (ns.clamp(0.0, 1000.0) / 1000.0).sqrt()))
}

fn material(m: &ufbx::Material, path: &Path, model: &mut Model, images: &mut HashMap<String, usize>) -> Material {
    let (pbr, fbx) = (&m.pbr, &m.fbx);
    let mut map = |maps: &[&MaterialMap]| {
        let t = maps.iter().find_map(|m| m.texture.as_ref().filter(|_| m.texture_enabled))?;
        // Ebenen- und Shader-Texturen: die erste Datei darunter
        let t = if t.has_file || t.file_textures.is_empty() { t } else { &t.file_textures[0] };
        let names = [&*t.relative_filename, &*t.filename, &*t.absolute_filename];
        let key = names.iter().find(|n| !n.is_empty()).map_or_else(|| t.element.name.to_string(), |n| n.replace('\\', "/"));
        Some(*images.entry(key.clone()).or_insert_with(|| {
            let source = if t.content.is_empty() {
                find_image(path, &names).map_or(ImageSource::Missing, ImageSource::File)
            } else {
                ImageSource::Bytes(t.content.as_ref().into())
            };
            let name = Path::new(&key).file_name().map_or_else(|| "texture".into(), |f| f.to_string_lossy().into_owned());
            model.images.push(Image { name, source });
            model.images.len() - 1
        }))
    };
    let first = |v: &MaterialMap, default: f32| if v.has_value { v.value_vec4.x as f32 } else { default };
    let channel = |image: Option<usize>, invert: bool| image.map(|image| Channel { image, channel: 0, invert });

    let mut out = Material { name: m.element.name.to_string(), double_sided: m.features.double_sided.enabled, ..Default::default() };
    let base_map = map(&[&pbr.base_color, &fbx.diffuse_color]);
    let c = pbr.base_color.value_vec4;
    let factor = first(&pbr.base_factor, 1.0);
    // Mit Textur steht in der Farbe oft nur ein Rest aus dem Export (Schwarz oder Grau). Alle Importer nehmen dann die Textur.
    out.base = if base_map.is_some() || !pbr.base_color.has_value { [1.0; 4] } else { [c.x as f32 * factor, c.y as f32 * factor, c.z as f32 * factor, 1.0] };
    out.base_map = base_map;

    let opacity = first(&pbr.opacity, 1.0);
    if let Some(image) = map(&[&pbr.opacity, &fbx.transparency_color, &fbx.transparency_factor]) {
        out.alpha = Alpha::Mask;
        if Some(image) != base_map {
            out.alpha_map = Some(Channel { image, channel: 0, invert: false });
        }
    } else if opacity > 0.0 && opacity < 0.999 {
        // Deckkraft 0 ohne Textur ist ein verbreiteter Exportfehler.
        out.alpha = Alpha::Blend;
        out.base[3] = opacity;
    }

    let inverted = m.features.roughness_as_glossiness.enabled;
    let gloss = map(&[&pbr.glossiness]);
    let rough = map(&[&pbr.roughness]);
    out.roughness_map = channel(rough, inverted).or(channel(gloss, true));
    out.roughness = if out.roughness_map.is_some() { 1.0 } else { exponent_roughness(m).unwrap_or_else(|| first(&pbr.roughness, 0.75)).clamp(0.0, 1.0) };
    out.metallic_map = channel(map(&[&pbr.metalness]), false);
    out.metallic = if out.metallic_map.is_some() { 1.0 } else { first(&pbr.metalness, 0.0).clamp(0.0, 1.0) };
    out.occlusion_map = channel(map(&[&pbr.ambient_occlusion]), false);
    out.normal_map = map(&[&pbr.normal_map, &fbx.normal_map, &fbx.bump]);

    let e = pbr.emission_color.value_vec4;
    let strength = first(&pbr.emission_factor, 1.0);
    out.emissive_map = map(&[&pbr.emission_color, &fbx.emission_color]);
    if out.emissive_map.is_some() {
        out.emissive = [1.0; 3];
    } else if pbr.emission_color.has_value {
        out.emissive = [e.x as f32 * strength, e.y as f32 * strength, e.z as f32 * strength];
    }
    out
}
