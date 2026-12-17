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
            let Some(id) = doc.attr(n, "shapeId").and_then(|v| v.parse().ok()) else {
                continue;
            };
            let Some(shapes::Entity::Mesh(m)) = doc.shape_entity(id) else { continue };
            if m.indices.is_empty() {
                continue;
            }
            let mut indices = m.indices_u32().into_owned();
            if indices.len() % 3 != 0 || indices.iter().any(|&i| i as usize >= m.positions.len()) {
                return Err("Ungültige Dreiecksindizes".into());
            }
            if matrix.determinant() < 0. {
                for tri in indices.chunks_exact_mut(3) {
                    tri.swap(1, 2)
                }
            }
            let normal = matrix.inverse().transpose();
            let normals = m
                .normals
                .iter()
                .flatten()
                .map(|&v| normal.transform_vector3(Vec3::from(v)).normalize_or_zero().to_array())
                .collect();
            let positions = m.positions.iter().map(|&v| matrix.transform_point3(Vec3::from(v)).to_array()).collect();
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
