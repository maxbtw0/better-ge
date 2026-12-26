//! Scene parts that FS25 scripts expect in another shape than FS22: the axis of
//! crane slewing, flashing beacons and pastures the player can fence.
use super::*;
use i3dxml::NodeId;
use scene::glam::{Mat3, Mat4, Vec2, Vec3};
use scene::MapDocument;

fn number(v: f32) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn vector(v: Vec3) -> String {
    v.to_array().map(number).join(" ")
}

/// Writes `turn * local` (or `local * turn`) back as translation and rotation.
fn place(scene: &mut Document, node: NodeId, m: Mat4, scale: Vec3) {
    let r = Mat3::from_mat4(m) * Mat3::from_diagonal(scale.recip());
    scene.set(node, "translation", &vector(m.w_axis.truncate()));
    scene.set(node, "rotation", &vector(scene::math::euler_xyz_deg(&r)));
}

fn scale(scene: &Document, node: NodeId) -> Vec3 {
    scene::math::parse_vec3(scene.get_raw(node, "scale").unwrap_or(""), Vec3::ONE)
}

/// FS25 aims cranes at a tree only if they slew around Y with Z pointing
/// forward, as all of its own do. Some FS22 cranes slew around Z.
pub(super) fn crane_axis(
    config: &mut Document,
    scene: &mut Document,
    paths: &PathConfig,
    log: &mut Vec<String>,
) -> Result<()> {
    let Some(align) = config
        .iter_tag("automaticArmControlHarvester")
        .next()
        .and_then(|a| config.find(a, "xAlignment"))
    else {
        return Ok(());
    };
    let view = MapDocument::from_document(scene.clone(), None, paths.clone());
    let node = |config: &Document, n, key: &str| {
        let v = config.get(n, key)?;
        placeable::resolve(config, &view, &v).ok()
    };
    let Some(dummy) = node(config, align, "movingToolNode") else { return Ok(()) };
    let Some(tool) = config.iter_tag("movingTool").find(|&n| node(config, n, "node") == Some(dummy)) else {
        return Ok(());
    };
    if config.find(tool, "rotation").and_then(|r| config.get_raw(r, "rotationAxis")) != Some("3") {
        return Ok(());
    }
    let turned = [Some(dummy), node(config, tool, "delayedNode")].into_iter().flatten().collect::<BTreeSet<_>>();
    let mut blocked = view.world_matrix(dummy).is_none_or(|m| m.z_axis.y < 0.7);
    // The turn moves into the parent, every other node keeps its place.
    let mut parents = BTreeMap::new();
    let mut fixed = BTreeSet::new();
    for &n in &turned {
        let spin = scene::math::parse_vec3(scene.get_raw(n, "rotation").unwrap_or(""), Vec3::ZERO);
        blocked |= scene.tag(n) != "TransformGroup" || spin.truncate().length() > 0.01 || scale(scene, n) != Vec3::ONE;
        let Some(parent) = scene.parent(n).filter(|&p| scene.tag(p) == "TransformGroup") else {
            blocked = true;
            continue;
        };
        blocked |= scale(scene, parent) != Vec3::ONE;
        parents.insert(parent, n);
        fixed.insert(parent);
        fixed.extend(scene.children(parent).chain(scene.children(n)).filter(|c| !turned.contains(c)));
    }
    const ANGLES: [&str; 5] = ["startRot", "endRot", "rotationActive", "rotationInactive", "rotation"];
    const PLACES: [&str; 4] = ["startTrans", "endTrans", "translationActive", "translationInactive"];
    let mut angles = vec![];
    for n in config.iter() {
        let Some(target) = node(config, n, "node") else { continue };
        let has = |keys: &[&str]| keys.iter().any(|k| config.get_raw(n, k).is_some());
        if fixed.contains(&target) {
            // Something else turns or moves a neighbour in its own axes.
            blocked |= has(&ANGLES) || has(&PLACES) || matches!(config.tag(n), "movingTool" | "movingPart");
        } else if turned.contains(&target) {
            blocked |= has(&PLACES);
            for key in ANGLES {
                let Some(v) = config.get_raw(n, key) else { continue };
                match v.split_whitespace().collect::<Vec<_>>()[..] {
                    [x, y, z] if [x, y].iter().all(|v| v.parse() == Ok(0.0)) => {
                        angles.push((n, key, format!("0 {z} 0")))
                    }
                    _ => blocked = true,
                }
            }
        }
    }
    if blocked || parents.len() != turned.len() {
        log.push(t!("Check – crane swivels around the Z axis, FS25 does not turn it to the tree by itself (conversion is ambiguous)").into());
        return Ok(());
    }
    // Both turns map Y to the old Z axis. The new Z axis has to point forward.
    let forward = view.world_matrix(dummy).is_some_and(|m| m.y_axis.z > 0.0);
    let turn = if forward {
        Mat4::from_mat3(Mat3::from_cols(Vec3::NEG_X, Vec3::Z, Vec3::Y))
    } else {
        Mat4::from_mat3(Mat3::from_cols(Vec3::X, Vec3::Z, Vec3::NEG_Y))
    };
    let back = turn.inverse();
    let local = |n| view.local_matrix(n).unwrap_or_default();
    for (parent, n) in parents {
        place(scene, parent, local(parent) * turn, Vec3::ONE);
        for c in scene.children(parent).filter(|&c| c != n).chain(scene.children(n)).collect::<Vec<_>>() {
            let s = scale(scene, c);
            place(scene, c, back * local(c), s);
        }
        let spin = scene::math::parse_vec3(scene.get_raw(n, "rotation").unwrap_or(""), Vec3::ZERO).z;
        scene.set(n, "translation", &vector(back.transform_vector3(local(n).w_axis.truncate())));
        scene.set(n, "rotation", &vector(Vec3::Y * spin));
    }
    for (n, key, value) in angles {
        config.set(n, key, &value);
    }
    for n in config.descendants(tool).collect::<Vec<_>>() {
        if config.get_raw(n, "rotationAxis") == Some("3") {
            config.set(n, "rotationAxis", "2");
        }
    }
    config.set(align, "speedScale", "1");
    log.push(t!("Crane rotation switched to the Y axis so FS25 turns the crane to the tree").into());
    Ok(())
}

const RAMP: usize = 64;

/// The FS25 beacon script lets light slot 1 flash. The shader variation for
/// FS22 meshes keeps its colour in the vertices and only knows slot 0. The
/// lamp gets the light texture and second UV set of the game's own lamps.
/// Returns the new shapes file and the texture.
pub(super) fn beacon_lights(
    scene: &mut Document,
    name: &str,
    binary: &[u8],
) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    let materials = scene
        .iter_tag("Material")
        .filter(|&m| {
            scene.get_raw(m, "customShaderVariation") == Some("staticLight_vertex")
                && scene.children(m).any(|n| scene.get_raw(n, "name") == Some("blinkMulti"))
        })
        .collect::<Vec<_>>();
    let ids = materials
        .iter()
        .filter_map(|&m| scene.get_raw(m, "materialId")?.parse::<u32>().ok())
        .collect::<BTreeSet<_>>();
    let lamps = scene
        .iter_tag("Shape")
        .filter(|&s| {
            scene
                .get_raw(s, "materialIds")
                .is_some_and(|v| i3dxml::id_list(v).flatten().any(|id| ids.contains(&id)))
        })
        .filter_map(|s| scene.get_raw(s, "shapeId")?.parse::<u32>().ok())
        .collect::<BTreeSet<_>>();
    let mut shapes = shapes::ShapesFile::from_bytes(binary)?;
    let mut meshes = shapes
        .entities
        .iter_mut()
        .filter_map(|e| match e {
            shapes::Entity::Mesh(m) if lamps.contains(&m.id) && m.colors.is_some() => Some(m),
            _ => None,
        })
        .collect::<Vec<_>>();
    if meshes.is_empty() || meshes.len() != lamps.len() {
        return Ok(None);
    }
    // All colours sorted by brightness, so that edges between them blend.
    let key = |c: &[f32; 4]| {
        let c = [c[0], c[1], c[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
        (c[0] * 3 + c[1] * 6 + c[2], c)
    };
    let colors = meshes
        .iter()
        .flat_map(|m| m.colors.iter().flatten().map(key))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let last = (colors.len() - 1).max(1) as f32;
    let block = |i: usize| (i as f32 / last * (RAMP - 1) as f32).round() as usize;
    for m in &mut meshes {
        let uv = m
            .colors
            .iter()
            .flatten()
            .map(|c| {
                let at = colors.binary_search(&key(c)).unwrap_or(0);
                [1.0 + (block(at) as f32 + 0.5) / RAMP as f32, 0.5]
            })
            .collect();
        m.uvs[1] = Some(uv);
        // One more density per subset belongs to the new UV set.
        let (indices, uv) = (m.indices_u32().to_vec(), m.uvs[1].clone().unwrap());
        for s in &mut m.subsets {
            let range = s.first_index as usize..(s.first_index + s.num_indices) as usize;
            let density = shapes::uv_density(&m.positions, &uv, indices.get(range).unwrap_or(&[]));
            if !s.uv_densities.is_empty() {
                s.uv_densities.truncate(1);
                s.uv_densities.push(density);
            }
        }
        (m.uvs[2], m.uvs[3]) = (None, None);
        m.sync_options();
    }
    let file_id = scene
        .iter_tag("File")
        .filter_map(|n| scene.get_raw(n, "fileId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let files = scene.iter_tag("Files").next().ok_or(t!("I3D without file list"))?;
    let file = scene.create_element_with("File", &[("fileId", &file_id.to_string()), ("filename", name)]);
    scene.append_child(files, file)?;
    for m in materials {
        scene.set(m, "customShaderVariation", "staticLight");
        for n in scene.children(m).collect::<Vec<_>>() {
            if scene.get_raw(n, "name") == Some("lightTypeBitMask") {
                scene.remove(n)?;
            }
        }
        let map = scene.create_element_with(
            "Custommap",
            &[("name", "lightsIntensity"), ("fileId", &file_id.to_string())],
        );
        scene.append_child(m, map)?;
    }
    let ramp = (0..RAMP)
        .map(|b| {
            let at = b as f32 / (RAMP - 1) as f32 * last;
            let color = |i: usize| Vec3::from(colors[i.min(colors.len() - 1)].1.map(|v| v as f32 / 255.0));
            color(at as usize).lerp(color(at as usize + 1), at.fract())
        })
        .collect::<Vec<_>>();
    Ok(Some((shapes.to_bytes()?, light_texture(&ramp))))
}

/// BC1 texture with one plain block per colour. The shader reads it as sRGB.
fn light_texture(colors: &[Vec3]) -> Vec<u8> {
    let mut out = vec![0; 128];
    let mut put = |at: usize, v: u32| out[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, u32::from_le_bytes(*b"DDS "));
    for (at, v) in [(4, 124), (8, 0x81007), (12, 4), (16, colors.len() as u32 * 4), (20, colors.len() as u32 * 8)] {
        put(at, v);
    }
    for (at, v) in [(28, 1), (76, 32), (80, 4), (84, u32::from_le_bytes(*b"DXT1")), (108, 0x1000)] {
        put(at, v);
    }
    for c in colors {
        let c = c.to_array().map(|v| {
            if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
        });
        let part = |v: f32, max: f32| (v.clamp(0.0, 1.0) * max).round() as u16;
        let packed = part(c[0], 31.0) << 11 | part(c[1], 63.0) << 5 | part(c[2], 31.0);
        out.extend(packed.to_le_bytes());
        out.extend([0; 6]);
    }
    out
}

fn inside(p: Vec2, polygon: &[Vec2]) -> bool {
    let mut odd = false;
    for (i, a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
    }
    odd
}

/// The player places the last fence section. Like in the game's own barns the
/// walking area then comes from that fence plus a flat mesh for the barn, and
/// the build menu uses the brush for barns.
pub(super) fn pasture(
    config: &mut Document,
    scene: &mut Document,
    paths: &PathConfig,
    binary: &[u8],
    log: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    let sections = config.iter_tag("section").collect::<Vec<_>>();
    let Some(&custom) = sections.iter().find(|&&s| config.get_raw(s, "customizable") == Some("true")) else {
        return Ok(None);
    };
    let view = MapDocument::from_document(scene.clone(), None, paths.clone());
    let nav = config.iter_tag("navigation").next();
    let mut bytes = None;
    if let Some(nav) = nav.filter(|&n| config.get_raw(n, "filename").is_some()) {
        let root = config
            .get(nav, "rootNode")
            .and_then(|v| placeable::resolve(config, &view, &v).ok());
        let below = |r| {
            scene
                .descendants(r)
                .filter(|&n| scene.tag(n) == "Shape" && scene.get_raw(n, "buildNavMeshMask").is_some())
                .collect::<Vec<_>>()
        };
        let planes = root.map(below).filter(|p| !p.is_empty()).unwrap_or_else(|| {
            // FS22 built the area next to its source shapes.
            let built = scene.iter_tag("NavigationMesh").next().and_then(|n| scene.parent(n));
            built.map_or(vec![], below)
        });
        let posts = |s| {
            config
                .children(s)
                .filter_map(|n| config.get(n, "node"))
                .filter_map(|v| placeable::resolve(config, &view, &v).ok())
                .filter_map(|n| view.world_matrix(n))
                .map(|m| Vec2::new(m.w_axis.x, m.w_axis.z))
                .collect::<Vec<_>>()
        };
        let fence = posts(custom);
        let (Some(root), false, true) = (root, planes.is_empty(), fence.len() > 2) else {
            config.remove_attr(custom, "customizable");
            log.push(t!("Check – pasture fence stays fixed, the walking area in the barn is not stored in the model").into());
            return Ok(None);
        };
        let mut shapes = shapes::ShapesFile::from_bytes(binary)?;
        let mut triangles: Vec<[Vec3; 3]> = vec![];
        let mut height = 0.0;
        for &n in &planes {
            let (Some(m), Some(mesh)) = (view.world_matrix(n), view.shape_id(n).and_then(|id| shapes.mesh(id))) else {
                continue;
            };
            let points = mesh.positions.iter().map(|&p| m.transform_point3(p.into())).collect::<Vec<_>>();
            let center = points.iter().sum::<Vec3>() / points.len().max(1) as f32;
            height = center.y;
            if !inside(Vec2::new(center.x, center.z), &fence) {
                triangles.extend(mesh.indices_u32().chunks_exact(3).map(|t| [0, 1, 2].map(|i| points[t[i] as usize])));
            }
        }
        // Short fixed pieces run around a corner that the straight line between
        // the ends of the pasture fence cuts off.
        let mut corner = vec![fence[fence.len() - 1]];
        let mut rest = sections.iter().filter(|&&s| s != custom).flat_map(|&s| posts(s)).collect::<Vec<_>>();
        if !triangles.is_empty() && !rest.is_empty() {
            while !rest.is_empty() {
                let from = *corner.last().unwrap();
                let next = (0..rest.len())
                    .min_by(|&a, &b| rest[a].distance(from).total_cmp(&rest[b].distance(from)))
                    .unwrap();
                corner.push(rest.swap_remove(next));
            }
            corner.push(fence[0]);
            for i in 1..corner.len() - 1 {
                triangles.push([corner[0], corner[i], corner[i + 1]].map(|p| Vec3::new(p.x, height, p.y)));
            }
        }
        for t in &mut triangles {
            if (t[1] - t[0]).cross(t[2] - t[0]).y < 0.0 {
                t.swap(1, 2);
            }
        }
        triangles.retain(|t| (t[1] - t[0]).cross(t[2] - t[0]).y > 1e-3);
        for &n in &planes {
            for key in ["buildNavMeshMask", "static", "collisionFilterGroup", "collisionFilterMask"] {
                scene.remove_attr(n, key);
            }
        }
        config.remove_attr(nav, "filename");
        if !triangles.is_empty() {
            let inverse = view.world_matrix(root).unwrap_or_default().inverse();
            let mut mesh = scene::Primitive::Plane.geometry();
            mesh.positions = triangles.iter().flatten().map(|&p| inverse.transform_point3(p).into()).collect();
            let count = mesh.positions.len();
            mesh.normals = vec![[0.0, 1.0, 0.0]; count];
            mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; count];
            mesh.uvs = mesh.positions.iter().map(|p| [p[0], p[2]]).collect();
            mesh.indices = (0..count as u32).collect();
            let id = shapes.entities.iter().filter_map(|e| e.id()).max().unwrap_or(0) + 1;
            let version = shapes.version;
            let mut mesh = mesh.to_mesh("navigationMeshShape", id, version);
            mesh.tangents = None;
            mesh.options |= shapes::opt::CPU_MESH;
            mesh.sync_options();
            shapes.entities.push(shapes::Entity::Mesh(mesh));
            bytes = Some(shapes.to_bytes()?);
            let node_id = scene
                .iter()
                .filter_map(|n| scene.get_raw(n, "nodeId")?.parse::<u32>().ok())
                .max()
                .unwrap_or(0)
                + 1;
            let material = scene.get_raw(planes[0], "materialIds").unwrap_or("").to_owned();
            let shape = scene.create_element_with(
                "Shape",
                &[
                    ("name", "navigationMeshShape"), ("shapeId", &id.to_string()), ("nodeId", &node_id.to_string()),
                    ("castsShadows", "true"), ("receiveShadows", "true"), ("nonRenderable", "true"),
                    ("materialIds", &material), ("objectMask", "0xfe"),
                ],
            );
            scene.append_child(root, shape)?;
            let view = MapDocument::from_document(scene.clone(), None, paths.clone());
            config.set(nav, "shape", &view.index_path(shape).ok_or(t!("Walking area without path"))?);
            config.remove_attr(nav, "rootNode");
        }
    }
    menu(config)?;
    log.push(t!("The pasture fence can be set while placing, the animals' walking area follows the fence").into());
    Ok(bytes)
}

/// FS25 only builds walking areas from shapes it can read on the CPU.
pub(super) fn walking_shapes(
    configs: &[&Document],
    scene: &Document,
    paths: &PathConfig,
    binary: &[u8],
) -> Result<Option<Vec<u8>>> {
    let view = MapDocument::from_document(scene.clone(), None, paths.clone());
    let ids = configs
        .iter()
        .filter_map(|c| {
            let nav = c.iter_tag("navigation").next()?;
            view.shape_id(placeable::resolve(c, &view, &c.get(nav, "shape")?).ok()?)
        })
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        return Ok(None);
    }
    let mut shapes = shapes::ShapesFile::from_bytes(binary)?;
    let mut changed = false;
    for e in &mut shapes.entities {
        let shapes::Entity::Mesh(m) = e else { continue };
        if ids.contains(&m.id) && m.options & shapes::opt::CPU_MESH == 0 {
            m.options |= shapes::opt::CPU_MESH;
            changed = true;
        }
    }
    Ok(changed.then(|| shapes.to_bytes()).transpose()?)
}

/// Barns that share a scene also share its walking area. The first one builds
/// it, others with the same fence take it over.
pub(super) fn pastures(
    configs: Vec<&mut Document>,
    scene: &mut Document,
    paths: &PathConfig,
    binary: &[u8],
    log: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    let view = MapDocument::from_document(scene.clone(), None, paths.clone());
    let layout = |c: &Document| {
        let nav = c.iter_tag("navigation").next()?;
        let node = |n, key: &str| placeable::resolve(c, &view, &c.get(n, key)?).ok();
        let posts = c
            .iter_tag("section")
            .map(|s| c.children(s).map(|n| node(n, "node")).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        Some((c.get_raw(nav, "filename").map(str::to_owned), node(nav, "rootNode"), posts))
    };
    let mut first: Option<(_, Vec<(String, String)>)> = None;
    let mut bytes = None;
    for config in configs {
        let Some(custom) = config.iter_tag("section").find(|&s| config.get_raw(s, "customizable").is_some()) else {
            continue;
        };
        let own = layout(config);
        let nav = config.iter_tag("navigation").next();
        match (&first, nav) {
            (None, _) => {
                bytes = pasture(config, scene, paths, binary, log)?;
                let attrs = nav.map_or(vec![], |n| {
                    config.attrs(n).map(|(k, v)| (k.to_owned(), i3dxml::unescape(v).into_owned())).collect()
                });
                if config.get_raw(custom, "customizable").is_some() {
                    first = Some((own, attrs));
                }
            }
            (Some((same, attrs)), Some(nav)) if *same == own => {
                for key in ["filename", "rootNode", "shape"] {
                    config.remove_attr(nav, key);
                }
                for (k, v) in attrs {
                    config.set(nav, k, v);
                }
                // Names of the first barn may be missing here.
                if let Some(root) = config.get(nav, "rootNode").filter(|v| !v.contains('>')) {
                    let known = config.iter_tag("i3dMapping").any(|m| config.get(m, "id").as_ref() == Some(&root));
                    if !known {
                        let path = own.as_ref().and_then(|o| view.index_path(o.1?)).ok_or(t!("Walking area without path"))?;
                        config.set(nav, "rootNode", &path);
                    }
                }
                menu(config)?;
            }
            _ => {
                config.remove_attr(custom, "customizable");
                log.push(t!("Check – pasture fence stays fixed, several barns use the same scene with a different fence").into());
            }
        }
    }
    Ok(bytes)
}

/// Build menu entry and meadow like the game's own barns with a free fence.
fn menu(config: &mut Document) -> Result<()> {
    let root = config.root();
    let text = |config: &Document, n| config.child_nodes(n).iter().copied().find(|&t| config.text(t).is_some());
    if let Some(store) = config.find(root, "storeData") {
        let kind = config.find(store, "brush").and_then(|b| config.find(b, "type")).and_then(|n| text(config, n));
        if let Some(kind) = kind {
            config.set_text(kind, "husbandry");
        }
        const FREE: &str = "$l10n_function_adjustableMeadow";
        let list = config.find(store, "functions");
        if let Some(list) = list.filter(|&l| !config.children(l).any(|n| config.element_text(n).as_deref() == Some(FREE))) {
            let source = Document::parse(format!("<function>{FREE}</function>"))?;
            let n = config.copy_subtree(&source, source.root())?;
            config.append_child(list, n)?;
        }
    }
    let Some(barn) = config.find(root, "husbandry").filter(|&h| config.find(h, "meadow").is_none()) else {
        return Ok(());
    };
    let animal = config.find(barn, "animals").and_then(|a| config.get_raw(a, "type")).unwrap_or("");
    let mut meadow = String::from("<meadow>");
    if matches!(animal, "COW" | "SHEEP") {
        for fruit in ["GRASS", "MEADOW"] {
            meadow += &format!(r#"<fruitType name="{fruit}" eatableStartGrowthState="greenMiddle" eatableEndGrowthState="harvestReady" eatenGrowthState="greenSmall"/>"#);
        }
    }
    meadow += r#"<createTask weedState="0"><fruit type="MEADOW" growthState="greenSmall"/><ground type="NONE"/><terrainGroundType name="grass"/></createTask></meadow>"#;
    let source = Document::parse(meadow)?;
    let n = config.copy_subtree(&source, source.root())?;
    config.append_child(barn, n)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(xml: &str) -> Document {
        Document::parse(xml).unwrap()
    }

    fn view(scene: &Document) -> MapDocument {
        MapDocument::from_document(scene.clone(), None, PathConfig::default())
    }

    /// The Rottne slews around Z. FS25 only turns cranes to the tree that slew
    /// around Y with Z pointing forward, like all of its own.
    #[test]
    fn cranes_slew_around_y() -> Result<()> {
        let mut xml = parse(
            r#"<vehicle><cylindered><movingTools><movingTool node="dummy" delayedNode="vis"><rotation rotMax="125" startRot="0" rotationAxis="3"/></movingTool><movingTool node="arm"><rotation rotationAxis="1"/></movingTool></movingTools></cylindered>
            <animations><animation><part node="dummy" startRot="0 0 10" endRot="0 0 0"/></animation></animations>
            <automaticArmControlHarvester><xAlignment movingToolNode="dummy" speedScale="-0.25"/></automaticArmControlHarvester>
            <i3dMappings><i3dMapping id="dummy" node="0>0|0"/><i3dMapping id="vis" node="0>1|0"/><i3dMapping id="arm" node="0>0|0|0|0"/></i3dMappings></vehicle>"#,
        );
        let half = |a: &str, b: &str| {
            format!(r#"<TransformGroup name="{a}Rot" translation="0 1 2" rotation="91.5 0 180" nodeId="{b}1"><TransformGroup name="{a}" nodeId="{b}2"><TransformGroup name="wrap" translation="0 0.7 0.5" rotation="82 0 -180" nodeId="{b}3"><TransformGroup name="arm" translation="0 0 3" nodeId="{b}4"/></TransformGroup></TransformGroup></TransformGroup>"#)
        };
        let mut scene = parse(&format!(
            r#"<i3D><Scene><TransformGroup name="root" nodeId="1">{}{}</TransformGroup></Scene></i3D>"#,
            half("dummy", "2"),
            half("vis", "3")
        ));
        let arms = |scene: &Document| {
            let v = view(scene);
            ["0>0|0|0|0", "0>1|0|0|0"].map(|p| v.world_matrix(v.node_by_index_path(p).unwrap()).unwrap())
        };
        let before = arms(&scene);
        crane_axis(&mut xml, &mut scene, &PathConfig::default(), &mut vec![])?;
        for (a, b) in before.iter().zip(arms(&scene)) {
            assert!(a.abs_diff_eq(b, 1e-3), "{a} {b}");
        }
        let v = view(&scene);
        for path in ["0>0|0", "0>1|0"] {
            let m = v.world_matrix(v.node_by_index_path(path).unwrap()).unwrap();
            assert!(m.y_axis.y > 0.99 && m.z_axis.z > 0.99, "{path} {m}");
        }
        let rotations = xml.iter_tag("rotation").map(|n| xml.get_raw(n, "rotationAxis").unwrap()).collect::<Vec<_>>();
        assert_eq!(rotations, ["2", "1"]);
        let part = xml.iter_tag("part").next().unwrap();
        assert_eq!(xml.get_raw(part, "startRot"), Some("0 10 0"));
        let align = xml.iter_tag("xAlignment").next().unwrap();
        assert_eq!(xml.get_raw(align, "speedScale"), Some("1"));
        Ok(())
    }

    /// The game sets light slot 1 to flashing. The variation for FS22 meshes
    /// only knows slot 0 and stays lit.
    #[test]
    fn beacons_flash_in_light_slot_one() -> Result<()> {
        let mut mesh = scene::Primitive::Cube.geometry().to_mesh("lamp", 1, 10);
        let colors = [[0.0, 0.0, 0.0, 1.0], [0.42, 0.07, 0.0, 1.0], [1.0, 0.16, 0.0, 1.0]];
        mesh.colors = Some((0..mesh.positions.len()).map(|i| colors[i % 3]).collect());
        mesh.sync_options();
        let file = shapes::ShapesFile { version: 10, seed: 1, entities: vec![shapes::Entity::Mesh(mesh)] };
        let mut scene = parse(
            r#"<i3D><Files><File fileId="4" filename="$data/shaders/vehicleShader.xml"/></Files><Materials><Material name="m" materialId="1" customShaderId="4" customShaderVariation="staticLight_vertex"><CustomParameter name="blinkMulti" value="2 5 50 0"/><CustomParameter name="lightTypeBitMask" value="2"/><CustomParameter name="lightIds0" value="0 0 0 0"/></Material></Materials><Scene><Shape shapeId="1" nodeId="2" materialIds="1"/></Scene></i3D>"#,
        );
        let (bytes, dds) = beacon_lights(&mut scene, "strobe.dds", &file.to_bytes()?)?.ok_or("Leuchte unverändert")?;
        let m = scene.iter_tag("Material").next().unwrap();
        assert_eq!(scene.get_raw(m, "customShaderVariation"), Some("staticLight"));
        let map = scene.iter_tag("Custommap").next().unwrap();
        assert_eq!(scene.get_raw(map, "name"), Some("lightsIntensity"));
        let id = scene.get_raw(map, "fileId").unwrap();
        assert!(scene.iter_tag("File").any(|f| scene.get_raw(f, "fileId") == Some(id) && scene.get_raw(f, "filename") == Some("strobe.dds")));
        assert!(!scene.write().contains("lightTypeBitMask"));
        let out = shapes::ShapesFile::from_bytes(&bytes)?;
        let mesh = out.mesh(1).unwrap();
        let uv = mesh.uvs[1].as_ref().unwrap();
        assert!(uv.iter().all(|p| p[0] > 1.0 && p[0] < 2.0 && p[1] > 0.0 && p[1] < 1.0));
        // Each vertex finds its colour in the texture, stored as sRGB.
        for (i, p) in uv.iter().enumerate().take(3) {
            let at = 128 + ((p[0] - 1.0) * 64.0) as usize * 8;
            let c = u16::from_le_bytes([dds[at], dds[at + 1]]);
            let red = f32::from(c >> 11) / 31.0;
            let want = [0.0, 0.68, 1.0][i];
            assert!((red - want).abs() < 0.04, "{i} {red}");
        }
        Ok(())
    }

    /// Animals walk inside the fence the player sets and in the barn. The fixed
    /// FS22 walking area would ignore the fence.
    #[test]
    fn pastures_use_the_players_fence() -> Result<()> {
        let mut xml = parse(
            r#"<placeable type="myBarn"><storeData><functions><function>x</function></functions><brush><type>placeable</type></brush></storeData><husbandry><animals type="SHEEP"><navigation rootNode="nav" filename="nav.i3d"/></animals>
            <fence><sections><section segmentId="SEGMENT"><node node="e"/><node node="f"/></section><section segmentId="SEGMENT" customizable="true"><node node="a"/><node node="b"/><node node="c"/><node node="d"/></section></sections></fence></husbandry>
            <i3dMappings><i3dMapping id="nav" node="0>0"/><i3dMapping id="a" node="0>1"/><i3dMapping id="b" node="0>2"/><i3dMapping id="c" node="0>3"/><i3dMapping id="d" node="0>4"/><i3dMapping id="e" node="0>5"/><i3dMapping id="f" node="0>6"/></i3dMappings></placeable>"#,
        );
        let post = |i: u32, x: f32, z: f32| format!(r#"<TransformGroup name="p" translation="{x} 0 {z}" nodeId="{i}"/>"#);
        let plane = |i: u32, x: f32| format!(r#"<Shape shapeId="1" name="plane" translation="{x} 0 5" nodeId="{i}" materialIds="1" static="true" buildNavMeshMask="0xfe"/>"#);
        let mut scene = parse(&format!(
            r#"<i3D><Scene><TransformGroup name="root" nodeId="1"><TransformGroup name="nav" nodeId="2">{}{}</TransformGroup>{}{}{}{}{}{}</TransformGroup></Scene></i3D>"#,
            plane(3, -10.0), plane(4, 3.0),
            post(5, -8.0, 0.0), post(6, -15.0, 0.0), post(7, -15.0, 10.0), post(8, 0.0, 10.0), post(9, 0.0, 0.0), post(10, -5.0, 0.0)
        ));
        let mesh = scene::Primitive::Plane.geometry().to_mesh("plane", 1, 7);
        let file = shapes::ShapesFile { version: 7, seed: 1, entities: vec![shapes::Entity::Mesh(mesh)] };
        let bytes = pasture(&mut xml, &mut scene, &PathConfig::default(), &file.to_bytes()?, &mut vec![])?
            .ok_or("keine Lauffläche")?;
        let nav = xml.iter_tag("navigation").next().unwrap();
        assert_eq!((xml.get_raw(nav, "filename"), xml.get_raw(nav, "rootNode")), (None, None));
        let v = view(&scene);
        let shape = v.node_by_index_path(xml.get_raw(nav, "shape").unwrap()).unwrap();
        assert_eq!(scene.get_raw(shape, "nonRenderable"), Some("true"));
        let id = scene.get_raw(shape, "shapeId").unwrap().parse::<u32>()?;
        let out = shapes::ShapesFile::from_bytes(&bytes)?;
        let mesh = out.mesh(id).unwrap();
        // CPU mesh with normals and one UV set, as in all barns of the game.
        assert_eq!(mesh.options, 0x0100_0003);
        // The plane in the pasture is gone, the barn and the corner behind the
        // closing line of the fence stay walkable.
        assert!(mesh.positions.iter().all(|p| p[0] > -8.01), "{:?}", mesh.positions);
        assert!(mesh.positions.iter().any(|p| p[0] > 3.0));
        assert!(mesh.positions.iter().any(|p| p[0].abs() < 1e-3 && p[2].abs() < 1e-3));
        for t in mesh.indices_u32().chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(mesh.positions[t[i] as usize]));
            assert!((b - a).cross(c - a).y > 0.0);
        }
        assert!(!scene.write().contains("buildNavMeshMask"));
        assert!(xml.write().contains("<type>husbandry</type>"));
        assert!(xml.write().contains("$l10n_function_adjustableMeadow"));
        assert!(xml.iter_tag("meadow").next().is_some());
        Ok(())
    }

    /// The coop of the Vogelsberg farmhouse names an empty group, its walking
    /// area lies elsewhere and only covers the pasture.
    #[test]
    fn walking_areas_outside_their_group_are_found() -> Result<()> {
        let mut xml = parse(
            r#"<placeable><husbandry><animals><navigation rootNode="0>0" filename="nav.i3d"/></animals><fence><sections><section customizable="true"><node node="0>1"/><node node="0>2"/><node node="0>3"/></section></sections></fence></husbandry></placeable>"#,
        );
        let mut scene = parse(r#"<i3D><Scene><TransformGroup nodeId="1"><TransformGroup nodeId="2"/><TransformGroup nodeId="3" translation="-9 0 -9"/><TransformGroup nodeId="4" translation="-9 0 9"/><TransformGroup nodeId="5" translation="9 0 0"/><TransformGroup nodeId="6"><Shape shapeId="1" nodeId="7" buildNavMeshMask="0xff"/><NavigationMesh shapeId="2" nodeId="8"/></TransformGroup><Shape shapeId="1" nodeId="9" translation="30 0 0" buildNavMeshMask="0xff"/></TransformGroup></Scene></i3D>"#);
        let mesh = scene::Primitive::Plane.geometry().to_mesh("plane", 1, 7);
        let file = shapes::ShapesFile { version: 7, seed: 1, entities: vec![shapes::Entity::Mesh(mesh)] };
        assert!(pasture(&mut xml, &mut scene, &PathConfig::default(), &file.to_bytes()?, &mut vec![])?.is_none());
        let nav = xml.iter_tag("navigation").next().unwrap();
        assert_eq!((xml.get_raw(nav, "rootNode"), xml.get_raw(nav, "filename")), (Some("0>0"), None));
        assert!(xml.write().contains("customizable"));
        Ok(())
    }

    /// Without the parts of the barn the walking area cannot be rebuilt.
    #[test]
    fn unknown_walking_areas_keep_their_fence() -> Result<()> {
        let mut xml = parse(
            r#"<placeable><storeData><brush><type>placeable</type></brush></storeData><husbandry><animals><navigation rootNode="0>0" filename="nav.i3d"/></animals><fence><sections><section customizable="true"><node node="0>0"/><node node="0>1"/><node node="0>2"/></section></sections></fence></husbandry></placeable>"#,
        );
        let mut scene = parse(r#"<i3D><Scene><TransformGroup nodeId="1"><TransformGroup nodeId="2"/><TransformGroup nodeId="3"/><TransformGroup nodeId="4"/></TransformGroup></Scene></i3D>"#);
        let file = shapes::ShapesFile { version: 7, seed: 1, entities: vec![] };
        let mut log = vec![];
        assert!(pasture(&mut xml, &mut scene, &PathConfig::default(), &file.to_bytes()?, &mut log)?.is_none());
        assert!(!xml.write().contains("customizable") && xml.write().contains("nav.i3d"));
        assert!(log.iter().any(|l| l.starts_with("Check – ")), "{log:?}");
        Ok(())
    }
}
