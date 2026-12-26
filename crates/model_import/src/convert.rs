//! Neutrales Modell → Shapes, Materialien und Nodes der i3d.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bridge::merge::{build_new, Returned};
use glam::{Mat3, Mat4, Vec3};
use rayon::prelude::*;
use scene::math::{fmt_g, fmt_vec3};
use scene::{Command, MapDocument, NewNode, NewParent, NodeId, PathConfig, Transform};
use shapes::Entity;

use crate::texture::Job;
use crate::*;

/// Kanten, die im Mittel flacher sind, werden geglättet, wenn die Datei keine Normalen hat (cos 45°).
const SMOOTH: f32 = 0.707;

/// Was [`prepare`] über die Map wissen muss.
#[derive(Clone, Debug)]
pub struct Target {
    /// Ordner der gespeicherten Map; `None` = noch nicht gespeichert.
    pub map_dir: Option<PathBuf>,
    pub paths: PathConfig,
    pub shapes_version: u8,
}

impl Target {
    pub fn of(map: &MapDocument) -> Self {
        Self { map_dir: map.path().map(|_| map.base_dir()), paths: map.path_config().clone(), shapes_version: map.shapes_version() }
    }
}

struct OutNode {
    parent: Option<usize>,
    tag: &'static str,
    attrs: Vec<(String, String)>,
    /// Mesh in `Prepared::meshes` und Material je Subset.
    mesh: Option<(usize, Vec<Option<usize>>)>,
    user: Vec<(String, &'static str, String)>,
    transform: Transform,
}

struct OutMaterial {
    name: String,
    attrs: Vec<(String, String)>,
    /// Slot, Datei.
    textures: Vec<(&'static str, PathBuf)>,
    bump_depth: Option<f32>,
}

/// Fertig umgerechnetes Modell, siehe [`insert`].
pub struct Prepared {
    name: String,
    nodes: Vec<OutNode>,
    meshes: Vec<shapes::Mesh>,
    materials: Vec<Option<OutMaterial>>,
    bounds: (Vec3, Vec3),
    textures: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Imported {
    pub roots: Vec<NodeId>,
    pub objects: usize,
    pub triangles: usize,
    pub materials: usize,
    pub textures: usize,
    pub warnings: Vec<String>,
}

/// Einheitenreste (0,01 · 100 · 0,0254 …) in der Skalierung, die besser in der Geometrie stecken.
fn unit_factor(scale: Vec3) -> Option<f32> {
    let s = scale.abs();
    let uniform = (s - Vec3::splat(s.x)).abs().max_element() <= s.x * 1e-4;
    let known = [0.001, 0.01, 0.1, 10.0, 100.0, 1000.0, 0.0254, 0.3048, 2.54, 1.0 / 0.0254, 1.0 / 2.54, 1.0 / 0.3048];
    (uniform && known.iter().any(|k| (s.x / k - 1.0).abs() < 1e-4)).then_some(s.x)
}

fn clean(mut t: Transform) -> Transform {
    let snap = |v: Vec3, eps: f32| Vec3::from(v.to_array().map(|c| if c.abs() < eps { 0.0 } else { c }));
    t.translation = snap(t.translation, 1e-6);
    t.rotation_deg = snap(t.rotation_deg, 1e-4);
    t.scale = Vec3::from(t.scale.to_array().map(|c| if (c - 1.0).abs() < 1e-5 { 1.0 } else { c }));
    t
}

struct Walk<'a> {
    model: &'a Model,
    options: &'a Options,
    /// Bringt Dateikoordinaten in die gewünschte Achsenlage.
    turn: Mat4,
    nodes: Vec<OutNode>,
    /// Mesh und eingerechnete Skalierung bzw. Spiegelung → Index in `wanted`.
    known: HashMap<(usize, [u32; 3]), usize>,
    wanted: Vec<(usize, Mat4)>,
    keep: Vec<bool>,
}

impl Walk<'_> {
    /// Hat der Node selbst oder darunter etwas, das in die Map kommt?
    fn kept(&mut self, n: usize) -> bool {
        let node = &self.model.nodes[n];
        let below = node.children.iter().fold(false, |any, &c| self.kept(c) | any);
        self.keep[n] = below
            || match node.content {
                Content::Mesh { .. } => true,
                Content::Light(_) => self.options.lights,
                Content::Camera { .. } => self.options.cameras,
                Content::Empty => !node.bone,
            };
        self.keep[n]
    }

    /// `rest`: beim Elternteil in die Geometrie gezogene Skalierung.
    fn visit(&mut self, n: usize, parent: Option<usize>, rest: Vec3) {
        if !self.keep[n] {
            return;
        }
        let model = self.model;
        let node = &model.nodes[n];
        let mut local = self.turn * node.local * self.turn.inverse();
        local.w_axis = (local.w_axis.truncate() * self.options.scale).extend(1.0);
        let mut t = Transform::from_matrix(&(Mat4::from_scale(rest) * local));
        // Spiegelungen beherrscht die Engine nicht verlässlich, sie wandern in die Geometrie.
        let mut push = Vec3::ONE;
        if t.scale.x * t.scale.y * t.scale.z < 0.0 {
            push.x = -1.0;
        }
        if let Some(f) = unit_factor(t.scale) {
            push *= f;
        }
        t.scale /= push;
        let t = clean(t);

        let mut attrs = Vec::new();
        let mut add = |k: &str, v: String| attrs.push((k.to_string(), v));
        add("name", safe_name(&node.name, "node"));
        if node.hidden {
            add("visibility", "false".into());
        }
        let mut mesh = None;
        let tag = match &node.content {
            Content::Mesh { mesh: m, materials } => {
                let key = (*m, push.to_array().map(f32::to_bits));
                let (turn, scale) = (self.turn, self.options.scale);
                let next = self.wanted.len();
                let id = *self.known.entry(key).or_insert(next);
                if id == next {
                    self.wanted.push((*m, Mat4::from_scale(push * scale) * turn));
                }
                add("castsShadows", "true".into());
                add("receiveShadows", "true".into());
                if materials.iter().flatten().any(|&m| model.materials[m].double_sided) {
                    add("doubleSided", "true".into());
                }
                mesh = Some((id, materials.clone()));
                "Shape"
            }
            Content::Light(l) if self.options.lights => {
                for (k, v) in scene::insert::light_attrs(l.kind).into_iter().filter(|(k, _)| *k != "rotation") {
                    let v = match k {
                        "color" => {
                            // Die Stärke steht je Programm in anderen Einheiten, übernommen wird nur der Farbton.
                            let max = l.color.iter().copied().fold(1e-6, f32::max);
                            l.color.map(|c| fmt_g(c / max)).join(" ")
                        }
                        "range" if l.kind != "directional" => fmt_g(l.range.map_or(20.0, |r| r * self.options.scale)),
                        "coneAngle" => fmt_g(l.cone.clamp(1.0, 179.0)),
                        _ => v.to_string(),
                    };
                    add(k, v);
                }
                "Light"
            }
            Content::Camera { fov, near, far, orthographic } if self.options.cameras => {
                add("fov", fmt_g(*fov));
                add("nearClip", fmt_g(near * self.options.scale));
                add("farClip", fmt_g(far * self.options.scale));
                if let Some(h) = orthographic {
                    add("orthographic", "true".into());
                    add("orthographicHeight", fmt_g(h * self.options.scale));
                }
                "Camera"
            }
            _ => {
                if let Some(lod) = &node.lod {
                    add("lodDistance", lod.iter().map(|d| fmt_g(d * self.options.scale)).collect::<Vec<_>>().join(" "));
                }
                "TransformGroup"
            }
        };
        let user = node.attributes.iter().filter(|a| !a.0.trim().is_empty()).map(|(k, t, v)| (safe_name(k, "attribute"), *t, safe_name(v, ""))).collect();
        self.nodes.push(OutNode { parent, tag, attrs, mesh, user, transform: t });
        let me = self.nodes.len() - 1;
        for &c in &node.children {
            self.visit(c, Some(me), push);
        }
    }
}

fn smooth_normals(mesh: &Mesh) -> Vec<Vec3> {
    let faces: Vec<Vec3> = mesh
        .corners
        .chunks_exact(3)
        .map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.positions[i as usize]);
            (b - a).cross(c - a)
        })
        .collect();
    // Punkte an derselben Stelle gehören zusammen, auch wenn sie mehrfach in der Datei stehen.
    let mut at: HashMap<[u32; 3], Vec<u32>> = HashMap::new();
    let key = |c: u32| mesh.positions[c as usize].to_array().map(|v| (v + 0.0).to_bits());
    for (i, &c) in mesh.corners.iter().enumerate() {
        at.entry(key(c)).or_default().push(i as u32 / 3);
    }
    mesh.corners
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let own = faces[i / 3];
            let unit = own.normalize_or_zero();
            let around = &at[&key(c)];
            // Sehr viele Flächen an einem Punkt (kaputte Netze) nicht quadratisch durchrechnen.
            let sum = around.iter().take(256).map(|&f| faces[f as usize]).filter(|f| f.normalize_or_zero().dot(unit) >= SMOOTH).sum::<Vec3>();
            let n = sum.normalize_or_zero();
            if n == Vec3::ZERO { if unit == Vec3::ZERO { Vec3::Y } else { unit } } else { n }
        })
        .collect()
}

/// Shape aus einem Mesh; liefert dazu den Slot je Subset.
fn build(mesh: &Mesh, m: &Mat4, version: u8) -> (shapes::Mesh, Vec<u32>) {
    let made = mesh.normals.is_none().then(|| smooth_normals(mesh));
    let normals = made.as_ref().or(mesh.normals.as_ref()).unwrap();
    let to_normal = Mat3::from_mat4(*m).inverse().transpose();
    let mut ret = Returned {
        verts: mesh.positions.iter().map(|&p| m.transform_point3(p).to_array()).collect(),
        corner_vert: mesh.corners.clone(),
        corner_normal: Some(normals.iter().map(|&n| (to_normal * n).try_normalize().unwrap_or(Vec3::Y).to_array()).collect()),
        corner_uv: mesh.uvs.clone(),
        corner_color: mesh.colors.clone(),
        tri_slot: mesh.tri_slot.clone(),
        ..Default::default()
    };
    if m.determinant() < 0.0 {
        fn swap<T>(v: &mut [T]) {
            v.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        }
        swap(&mut ret.corner_vert);
        ret.corner_normal.iter_mut().for_each(|v| swap(v));
        ret.corner_uv.iter_mut().flatten().for_each(|v| swap(v));
        ret.corner_color.iter_mut().for_each(|v| swap(v));
    }
    let slots: Vec<u32> = (0..=mesh.tri_slot.iter().copied().max().unwrap_or(0)).collect();
    let name = format!("{}Shape", safe_name(&mesh.name, "mesh"));
    build_new(&ret, &slots, &name, 0, version, false)
}

/// Rechnet Meshes um und schreibt die Texturen nach `assets/<Modell>/` neben die Map.
pub fn prepare(model: &Model, options: &Options, target: &Target) -> Result<Prepared> {
    if !(options.scale.is_finite() && options.scale > 0.0) {
        return invalid("Die Skalierung muss größer als 0 sein");
    }
    let mut warnings = model.warnings.clone();
    let turn = if options.z_up { Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) } else { Mat4::IDENTITY };
    let mut walk = Walk { model, options, turn, nodes: Vec::new(), known: HashMap::new(), wanted: Vec::new(), keep: vec![false; model.nodes.len()] };
    for &r in &model.roots {
        walk.kept(r);
    }
    let shown: Vec<usize> = model.roots.iter().copied().filter(|&r| walk.keep[r]).collect();
    // Mehrere Objekte bekommen eine gemeinsame Gruppe, damit sie sich zusammen verschieben lassen.
    let group = (shown.len() > 1).then(|| {
        let attrs = vec![("name".to_string(), safe_name(&model.name, "model"))];
        walk.nodes.push(OutNode { parent: None, tag: "TransformGroup", attrs, mesh: None, user: Vec::new(), transform: Transform::IDENTITY });
        0
    });
    for r in shown {
        walk.visit(r, group, Vec3::ONE);
    }
    let Walk { mut nodes, wanted, .. } = walk;

    let built: Vec<(shapes::Mesh, Vec<u32>)> = wanted.par_iter().map(|(m, matrix)| build(&model.meshes[*m], matrix, target.shapes_version)).collect();
    let boxes: Vec<_> = built.iter().map(|(m, _)| scene::math::bounds3(m.positions.iter().map(|&p| Vec3::from(p)))).collect();
    let mut world: Vec<Mat4> = Vec::with_capacity(nodes.len());
    let mut points = Vec::new();
    for n in &mut nodes {
        let m = n.parent.map_or(Mat4::IDENTITY, |p| world[p]) * n.transform.matrix();
        world.push(m);
        if let Some((id, materials)) = &mut n.mesh {
            *materials = built[*id].1.iter().map(|&s| materials.get(s as usize).copied().flatten()).collect();
            if let Some((lo, hi)) = boxes[*id] {
                points.extend(scene::math::box_corners(lo, hi).map(|p| m.transform_point3(p)));
            }
        }
    }
    let meshes: Vec<shapes::Mesh> = built.into_iter().map(|(m, _)| m).collect();
    if points.iter().any(|p| !p.is_finite()) {
        return invalid("Das Modell enthält ungültige Koordinaten");
    }
    if meshes.iter().any(|m| m.colors.is_some()) {
        warnings.push("Vertexfarben sind im Mesh enthalten, sichtbar werden sie nur mit einem passenden Shader".into());
    }

    let mut used = vec![false; model.materials.len()];
    nodes.iter().filter_map(|n| n.mesh.as_ref()).flat_map(|(_, m)| m).flatten().for_each(|&m| used[m] = true);
    let (files, textures) = if options.textures { textures(model, options, target, &used, &mut warnings)? } else { (HashMap::new(), 0) };
    let materials = model.materials.iter().enumerate().map(|(i, m)| used[i].then(|| material(m, files.get(&i).map_or(&[], Vec::as_slice)))).collect();
    let bounds = scene::math::bounds3(points).unwrap_or_default();
    Ok(Prepared { name: model.name.clone(), nodes, meshes, materials, bounds, textures, warnings })
}

type Files = HashMap<usize, Vec<(&'static str, PathBuf)>>;

fn jobs(m: &Material, images: &[Image], directx: bool) -> Vec<(&'static str, Job)> {
    let there = |i: usize| !matches!(images[i].source, ImageSource::Missing);
    let map = |i: Option<usize>| i.filter(|&i| there(i));
    let channel = |c: Option<Channel>| c.filter(|c| there(c.image));
    let mut out = Vec::new();
    if let Some(i) = map(m.base_map) {
        let alpha = (m.alpha != Alpha::Opaque).then(|| channel(m.alpha_map));
        out.push(("Texture", Job::Color { map: i, factor: m.base, alpha }));
    }
    if let Some(i) = map(m.normal_map) {
        out.push(("Normalmap", Job::Normal { map: i, flip_green: directx }));
    }
    let (r, o, k) = (channel(m.roughness_map), channel(m.occlusion_map), channel(m.metallic_map));
    if r.is_some() || o.is_some() || k.is_some() {
        out.push(("Glossmap", Job::Gloss { roughness: (m.roughness, r), occlusion: o, metallic: (m.metallic, k) }));
    }
    if let Some(i) = map(m.emissive_map).filter(|_| m.emissive != [0.0; 3]) {
        out.push(("Emissivemap", Job::Emissive { map: i, factor: m.emissive }));
    }
    out
}

/// Dateiname ohne Zeichen, an denen Spiel oder Dateisystem scheitern.
fn file_stem(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(80).collect();
    let s = s.trim_matches('_').to_string();
    if s.is_empty() { "texture".into() } else { s }
}

fn textures(model: &Model, options: &Options, target: &Target, used: &[bool], warnings: &mut Vec<String>) -> Result<(Files, usize)> {
    let mut list: Vec<Job> = Vec::new();
    let mut wants: Vec<(usize, &'static str, usize)> = Vec::new();
    for (i, m) in model.materials.iter().enumerate().filter(|(i, _)| used[*i]) {
        for (slot, job) in jobs(m, &model.images, options.directx_normals) {
            let at = list.iter().position(|j| *j == job).unwrap_or_else(|| {
                list.push(job);
                list.len() - 1
            });
            wants.push((i, slot, at));
        }
    }
    if list.is_empty() {
        return Ok((Files::new(), 0));
    }
    let Some(base) = &target.map_dir else {
        return invalid("Bitte zuerst die Map speichern: Die Texturen des Modells werden neben die Map gelegt");
    };
    let stem = file_stem(&model.name);
    let dir = base.join(scene::asset_catalog::INSTALL_DIR).join(&stem);
    if target.paths.is_protected(&dir) {
        return Err(scene::SceneError::ProtectedPath(dir).into());
    }
    let io = |path: &Path, source| ImportError::Io { path: path.to_path_buf(), source };
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    let mut names: Vec<String> = Vec::new();
    for job in &list {
        let image = job.main_image().map_or("", |i| &model.images[i].name);
        let image = Path::new(image).file_stem().unwrap_or_default().to_string_lossy();
        let suffix = job.suffix();
        let mut name = file_stem(&image);
        // „holz_diffuse“ nicht zu „holz_diffuse_diffuse“ machen
        for known in ["diffuse", "normal", "specular", "emissive"] {
            if let Some(cut) = name.len().checked_sub(known.len() + 1).filter(|&c| c > 0 && name.is_char_boundary(c)) {
                if name[cut..].eq_ignore_ascii_case(&format!("_{known}")) {
                    name.truncate(cut);
                }
            }
        }
        let taken = |n: &str| names.iter().any(|o| o.eq_ignore_ascii_case(n));
        let free = (1..).map(|i| if i == 1 { format!("{name}_{suffix}") } else { format!("{name}{i}_{suffix}") }).find(|n| !taken(n)).expect("endlos");
        names.push(free);
    }
    // Große Bilder brauchen viel Speicher, deshalb nacheinander; jedes nutzt alle Kerne.
    let mut files: Vec<Option<PathBuf>> = Vec::new();
    for (job, name) in list.iter().zip(&names) {
        files.push(match job.build(&model.images, options.max_texture) {
            Ok(Some(bytes)) => Some(write(&dir, name, &bytes).map_err(|e| io(&dir, e))?),
            Ok(None) => {
                warnings.push(format!("{name}: Das Bild ist eine Höhenkarte und keine Normal Map, sie entfällt"));
                None
            }
            Err(e) => {
                warnings.push(e);
                None
            }
        });
    }
    let mut out = Files::new();
    for (material, slot, at) in wants {
        if let Some(f) = &files[at] {
            out.entry(material).or_default().push((slot, f.clone()));
        }
    }
    Ok((out, files.iter().flatten().count()))
}

/// Schreibt `name.dds`. Eine vorhandene Datei bleibt: gleicher Inhalt wird mitbenutzt, sonst kommt eine Nummer dazu.
/// Der Pfad endet auf `.png`, so verweist die i3d auf Texturen.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    for i in 1.. {
        let (stem, kind) = name.rsplit_once('_').unwrap_or((name, "texture"));
        let name = if i == 1 { name.to_string() } else { format!("{stem}_v{i}_{kind}") };
        let file = dir.join(format!("{name}.dds"));
        if file.exists() {
            if std::fs::read(&file).is_ok_and(|old| old == bytes) {
                return Ok(file.with_extension("png"));
            }
            continue;
        }
        std::fs::write(&file, bytes)?;
        return Ok(file.with_extension("png"));
    }
    unreachable!()
}

fn material(m: &Material, textures: &[(&'static str, PathBuf)]) -> OutMaterial {
    let has = |slot: &str| textures.iter().any(|t| t.0 == slot);
    let unit = |v: f32| fmt_g(v.clamp(0.0, 1.0));
    let mut attrs = Vec::new();
    if !has("Texture") {
        attrs.push(("diffuseColor".to_string(), m.base.map(unit).join(" ")));
    }
    if !has("Glossmap") {
        attrs.push(("specularColor".to_string(), format!("{} 1 {}", unit(1.0 - m.roughness), unit(m.metallic))));
    }
    if !has("Emissivemap") && m.emissive_map.is_none() && m.emissive.iter().any(|&v| v > 0.0) {
        attrs.push(("emissiveColor".to_string(), format!("{} 1", m.emissive.map(|v| fmt_g(v.max(0.0))).join(" "))));
    }
    if m.alpha == Alpha::Blend {
        attrs.push(("alphaBlending".to_string(), "true".to_string()));
    }
    let bump_depth = (has("Normalmap") && (m.normal_scale - 1.0).abs() > 1e-3).then_some(m.normal_scale);
    OutMaterial { name: safe_name(&m.name, "material"), attrs, textures: textures.to_vec(), bump_depth }
}

/// Fügt das Modell in einem Undo-Schritt ein und wählt es aus.
pub fn insert(map: &mut MapDocument, prepared: Prepared, placement: Placement) -> Result<Imported> {
    let Prepared { name, mut nodes, meshes, materials, bounds: (lo, hi), textures, warnings } = prepared;
    let mut report = Imported { textures, warnings, ..Default::default() };
    if let Placement::At(point) = placement {
        let foot = Vec3::new((lo.x + hi.x) / 2.0, lo.y, (lo.z + hi.z) / 2.0);
        nodes.iter_mut().filter(|n| n.parent.is_none()).for_each(|n| n.transform.translation += point - foot);
    }
    let roots = map.with_transaction(&format!("{} importieren", safe_name(&name, "Modell")), |map| -> Result<Vec<NodeId>> {
        let mut ids = vec![None; materials.len()];
        for (i, m) in materials.iter().enumerate() {
            if let Some(m) = m {
                ids[i] = Some(add_material(map, m, &mut report.materials)?);
            }
        }
        // Dreiecke ohne Material bekommen das Standardmaterial, das der Editor auch für neue Körper nimmt.
        let bare = nodes.iter().filter_map(|n| n.mesh.as_ref()).any(|(_, m)| m.iter().any(Option::is_none));
        let default = if bare { Some(default_material(map, &mut report.materials)?) } else { None };
        let shape_ids: Vec<u32> = meshes
            .into_iter()
            .map(|mut m| {
                map.add_shape_entity(|id| {
                    m.id = id;
                    Entity::Mesh(m)
                })
            })
            .collect();
        let list: Vec<NewNode> = nodes
            .iter()
            .map(|n| {
                let mut attrs = n.attrs.clone();
                for (key, v, neutral) in [("translation", n.transform.translation, Vec3::ZERO), ("rotation", n.transform.rotation_deg, Vec3::ZERO), ("scale", n.transform.scale, Vec3::ONE)] {
                    if v != neutral {
                        attrs.push((key.into(), fmt_vec3(v)));
                    }
                }
                if let Some((mesh, slots)) = &n.mesh {
                    attrs.push(("shapeId".into(), shape_ids[*mesh].to_string()));
                    let slots: Vec<String> = slots.iter().map(|s| s.and_then(|s| ids[s]).or(default).unwrap_or(0).to_string()).collect();
                    attrs.push(("materialIds".into(), slots.join(",")));
                }
                NewNode { parent: n.parent.map_or(NewParent::Node(None), NewParent::Created), tag: n.tag.into(), attrs }
            })
            .collect();
        let created = map.create_nodes("Modell importieren", &list)?;
        let user: Vec<scene::attributes::UserAttrEdit> = nodes
            .iter()
            .zip(&created)
            .flat_map(|(n, &node)| n.user.iter().map(move |(name, kind, value)| scene::attributes::UserAttrEdit { node, name: name.clone(), value: Some((kind.to_string(), value.clone())) }))
            .collect();
        if !user.is_empty() {
            map.edit_user_attributes("Benutzerattribute", &user)?;
        }
        Ok(nodes.iter().zip(created).filter(|(n, _)| n.parent.is_none()).map(|(_, id)| id).collect())
    })?;
    for &r in &roots {
        for &n in map.subtree(r) {
            if let Some(m) = map.mesh(n) {
                report.objects += 1;
                report.triangles += m.num_triangles();
            }
        }
    }
    map.selection.set(roots.iter().copied());
    report.roots = roots;
    Ok(report)
}

fn new_material(map: &mut MapDocument, name: &str, attrs: &[(String, String)]) -> Result<(u32, NodeId)> {
    let doc = map.document();
    let section = doc.find(doc.root(), "Materials").ok_or_else(|| ImportError::Invalid("i3d ohne <Materials>".into()))?;
    let id = map.next_material_id();
    let mut all = vec![("name".to_string(), name.to_string()), ("materialId".to_string(), id.to_string())];
    all.extend_from_slice(attrs);
    let node = map.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs: all })?.created;
    Ok((id, node.ok_or_else(|| ImportError::Invalid("Material nicht angelegt".into()))?))
}

fn default_material(map: &mut MapDocument, count: &mut usize) -> Result<u32> {
    if let Some(id) = map.find_default_material() {
        return Ok(id);
    }
    *count += 1;
    let color = scene::insert::DEFAULT_DIFFUSE_COLOR.to_string();
    Ok(new_material(map, scene::insert::DEFAULT_MATERIAL_NAME, &[("diffuseColor".into(), color)])?.0)
}

fn add_material(map: &mut MapDocument, m: &OutMaterial, count: &mut usize) -> Result<u32> {
    let (id, node) = new_material(map, &m.name, &m.attrs)?;
    for (slot, file) in &m.textures {
        let filename = map.file_reference(file);
        map.execute(Command::SetMaterialTexture { material: node, slot: slot.to_string(), filename: Some(filename) })?;
    }
    if let Some(depth) = m.bump_depth {
        let doc = map.document();
        let normal = doc.children(node).find(|&c| doc.tag(c) == "Normalmap");
        if let Some(el) = normal {
            map.execute(Command::SetAttribute { node: el, name: "bumpDepth".into(), value: Some(fmt_g(depth)) })?;
        }
    }
    // Dasselbe Modell noch einmal importiert: vorhandenes Material gleichen Namens weiterbenutzen.
    let same = map.identical_material(id).filter(|&old| map.material(old).is_some_and(|o| o.name == m.name));
    if let Some(old) = same {
        map.execute(Command::DeleteNode { node })?;
        return Ok(old);
    }
    *count += 1;
    Ok(id)
}
