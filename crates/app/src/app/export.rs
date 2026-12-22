use super::*;
use scene::glam::{Mat4, Vec3};
use std::collections::HashSet;
use std::fs;
use std::io::{BufWriter, Write};

mod fbx;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn selection(map: &MapDocument, path: &Path, bundle: bool) -> Result<()> {
    if map.path_config().is_protected(path) {
        return Err("Export ins Spielverzeichnis ist gesperrt".into());
    }
    if map
        .path()
        .is_some_and(|p| crate::references::ref_key(path) == crate::references::ref_key(p))
    {
        return Err("Bitte einen anderen Dateinamen als die geöffnete Szene wählen".into());
    }
    if map.files().iter().any(|f| {
        f.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("i3d"))
            && crate::references::ref_key(path) == crate::references::ref_key(&f.path)
    }) {
        return Err("Eine referenzierte I3D darf nicht überschrieben werden".into());
    }
    let roots = actions::top_level(map, map.selection.nodes());
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match ext.as_str() {
        "i3d" => {
            let mut doc = map.selection_document(&roots, path)?;
            if bundle {
                let folder = format!("{}_files", path.file_stem().unwrap().to_string_lossy());
                let dir = path.with_file_name(&folder);
                if dir.exists() {
                    return Err(format!("Ordner {} existiert bereits. Bitte anderen Namen wählen.", dir.display()).into());
                }
                fs::create_dir(&dir)?;
                let mut pack = Package {
                    dir: dir.clone(),
                    names: HashMap::new(),
                };
                if let Err(e) = pack.copy_files(&mut doc, &format!("{folder}/"), 0) {
                    let _ = fs::remove_dir_all(&dir);
                    return Err(e);
                }
            }
            doc.save(path)?;
        }
        "obj" | "fbx" if !bundle => {
            let mut meshes = Vec::new();
            collect(map, &roots, Mat4::IDENTITY, &mut HashSet::new(), &mut meshes)?;
            if meshes.is_empty() {
                return Err("Die Auswahl enthält keine Dreiecke".into());
            }
            let mut out = BufWriter::new(fs::File::create(path)?);
            if ext == "obj" {
                obj(&meshes, &mut out)?
            } else {
                fbx::write(&meshes, &mut out)?
            }
            out.flush()?;
        }
        _ => return Err("Ungültiges Exportformat".into()),
    }
    tracing::info!(success = true, "Auswahl exportiert: {}", path.display());
    Ok(())
}

struct Package {
    dir: PathBuf,
    names: HashMap<PathBuf, String>,
}

impl Package {
    fn copy_files(&mut self, doc: &mut MapDocument, prefix: &str, depth: usize) -> Result<()> {
        if depth > 64 {
            return Err("Referenzen zu tief verschachtelt".into());
        }
        let mut edits = Vec::new();
        for f in doc.files() {
            let is_ref = f.path.extension().is_some_and(|x| x.eq_ignore_ascii_case("i3d"));
            let source = if is_ref || f.path.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) {
                f.path.clone()
            } else {
                assets::resolve_texture_path(&f.path).ok_or_else(|| format!("Datei fehlt: {}", f.path.display()))?
            };
            let key = source.canonicalize()?;
            let name = if let Some(name) = self.names.get(&key) {
                name.clone()
            } else {
                let name = format!("{:04}_{}", self.names.len() + 1, source.file_name().unwrap().to_string_lossy());
                let dest = self.dir.join(&name);
                self.names.insert(key, name.clone());
                if is_ref {
                    let src = open(doc, &source)?;
                    let mut nested = src.selection_document(&src.roots(), &dest)?;
                    self.copy_files(&mut nested, "", depth + 1)?;
                    nested.save(dest)?;
                } else {
                    fs::copy(source, dest)?;
                }
                name
            };
            edits.push(scene::Command::SetAttribute {
                node: f.node,
                name: "filename".into(),
                value: Some(format!("{prefix}{name}")),
            });
        }
        doc.execute_all("Exportpfade", edits)?;
        Ok(())
    }
}

fn open(doc: &MapDocument, path: &Path) -> Result<MapDocument> {
    Ok(MapDocument::open_with(
        path,
        scene::OpenOptions {
            paths: doc.path_config().clone(),
            load_shapes: true,
        },
    )?)
}

struct Mesh {
    name: String,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

fn collect(doc: &MapDocument, roots: &[scene::NodeId], base: Mat4, stack: &mut HashSet<PathBuf>, out: &mut Vec<Mesh>) -> Result<()> {
    for &root in roots {
        for &n in doc.subtree(root) {
            let matrix = base * doc.world_matrix(n).unwrap();
            if let Some(f) = doc.reference_file(n) {
                let key = f.path.canonicalize()?;
                if stack.len() > 64 || !stack.insert(key.clone()) {
                    return Err("Zyklische oder zu tiefe Referenz".into());
                }
                let nested = open(doc, &f.path)?;
                collect(&nested, &nested.roots(), matrix, stack, out)?;
                stack.remove(&key);
            }
            let Some(m) = doc.mesh(n) else { continue };
            if m.indices.is_empty() {
                continue;
            }
            let mut indices = m.absolute_indices().into_owned();
            if indices.len() % 3 != 0 || indices.iter().any(|&i| i as usize >= m.positions.len()) {
                return Err("Ungültige Dreiecksindizes".into());
            }
            if matrix.determinant() < 0. {
                for tri in indices.chunks_exact_mut(3) {
                    tri.swap(1, 2)
                }
            }
            // Teile eines Merged Meshes liegen im lokalen Raum ihres Bones, alles andere im Shape-Raum.
            let bones: Vec<Mat4> = match &m.skin {
                Some(shapes::Skin::SingleBlend(_)) if m.is_bone_local() => {
                    let bones = doc.skin_bones(&[n]).remove(&n).unwrap_or_default();
                    bones.into_iter().map(|b| b.and_then(|b| doc.world_matrix(b)).map_or(matrix, |world| base * world)).collect()
                }
                _ => Vec::new(),
            };
            let bone_of = |i: usize| match &m.skin {
                Some(shapes::Skin::SingleBlend(b)) => b.get(i).map(|&b| b as usize),
                _ => None,
            };
            let normal_matrices: Vec<Mat4> = bones.iter().map(|m| m.inverse().transpose()).collect();
            let normal = matrix.inverse().transpose();
            let at = |list: &[Mat4], shape: Mat4, i: usize| bone_of(i).and_then(|b| list.get(b).copied()).unwrap_or(shape);
            let normals = m
                .normals
                .iter()
                .flatten()
                .enumerate()
                .map(|(i, &v)| at(&normal_matrices, normal, i).transform_vector3(Vec3::from(v)).normalize_or_zero().to_array())
                .collect();
            let positions = m.positions.iter().enumerate().map(|(i, &v)| at(&bones, matrix, i).transform_point3(Vec3::from(v)).to_array()).collect();
            out.push(Mesh {
                name: doc.name(n).replace(['\n', '\r', '\0'], " "),
                positions,
                normals,
                uv: m.uvs[0].clone().unwrap_or_default(),
                indices,
            });
        }
    }
    Ok(())
}

fn obj(meshes: &[Mesh], out: &mut impl Write) -> Result<()> {
    let (mut v, mut t, mut n) = (1usize, 1usize, 1usize);
    for m in meshes {
        writeln!(out, "o {}", m.name)?;
        for [x, y, z] in &m.positions {
            writeln!(out, "v {x} {y} {z}")?
        }
        for [x, y] in &m.uv {
            writeln!(out, "vt {x} {y}")?
        }
        for [x, y, z] in &m.normals {
            writeln!(out, "vn {x} {y} {z}")?
        }
        for face in m.indices.chunks_exact(3) {
            write!(out, "f")?;
            for &i in face {
                let i = i as usize;
                write!(out, " {}", i + v)?;
                if !m.uv.is_empty() {
                    write!(out, "/{}", i + t)?
                } else if !m.normals.is_empty() {
                    write!(out, "/")?
                }
                if !m.normals.is_empty() {
                    write!(out, "/{}", i + n)?
                }
            }
            writeln!(out)?;
        }
        v += m.positions.len();
        t += m.uv.len();
        n += m.normals.len();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exported(doc: &MapDocument) -> Vec<Mesh> {
        let mut out = Vec::new();
        collect(doc, &doc.roots(), Mat4::IDENTITY, &mut HashSet::new(), &mut out).unwrap();
        out
    }

    /// Bug: Teile eines Merged Meshes lagen beim OBJ-/FBX-Export alle am Shape statt an ihrem Bone.
    #[test]
    fn merged_parts_are_exported_at_their_bones() {
        let meshes = exported(&crate::render_sync::tests::merged_doc());
        assert_eq!(meshes[0].positions[2], [10.0, 1.0, 0.0], "Bone 0 = Shape");
        assert_eq!(meshes[0].positions[5], [10.0, 6.0, 0.0], "Bone 1 liegt 5 m höher");
    }

    /// Bug: Subset-Indizes relativ zu `firstVertex` wurden beim Export und Picking nicht umgerechnet.
    #[test]
    fn relative_subset_indices_are_resolved() {
        let mut mesh = crate::render_sync::tests::merged_mesh();
        (mesh.skin, mesh.options) = (None, 0);
        mesh.sync_options();
        for p in &mut mesh.positions[3..] {
            p[1] += 5.0;
        }
        let subset = |first: u32| shapes::Subset { first_vertex: first, num_vertices: 3, first_index: first, num_indices: 3, uv_densities: vec![] };
        mesh.subsets = vec![subset(0), subset(3)];
        mesh.indices = shapes::Indices::U16(vec![0, 1, 2, 0, 1, 2]);
        let mut file = shapes::ShapesFile::new(10, 0);
        file.entities.push(shapes::Entity::Mesh(mesh));
        let xml = br#"<i3D name="t" version="1.6"><Scene><Shape name="a" shapeId="1" nodeId="1"/></Scene></i3D>"#;
        let doc = MapDocument::from_document_with_shapes(i3dxml::Document::from_bytes(xml).unwrap(), None, Default::default(), Some(file));
        assert_eq!(exported(&doc)[0].indices, [0, 1, 2, 3, 4, 5]);
        let (_, table) = crate::render_sync::build_geometry(&doc);
        let sync = crate::render_sync::RenderSync::extract(&doc, &table);
        let ray = crate::picking::Ray { origin: Vec3::new(0.0, 5.0, 10.0), dir: Vec3::NEG_Z };
        assert!(crate::picking::pick(&doc, &sync, None, &ray, Vec3::ZERO, false).is_some());
    }
}
