//! Open only the selected XML in memory. An archive is never extracted or executed.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use scene::{MapDocument, PathConfig};
use serde_json::{json, Value};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

use super::Result;

pub struct Project {
    pub path: PathBuf,
    pub scenes: Vec<String>,
    source: Source,
    metadata: Value,
}

enum Source {
    Single,
    Folder(Vec<(String, PathBuf)>),
    Archive,
}

fn extension(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|s| s.eq_ignore_ascii_case(ext))
}

pub fn within(root: &Path, path: &Path) -> Result<PathBuf> {
    let path = root.join(path).canonicalize()?;
    if !path.starts_with(root) {
        return Err("Path is outside the configured root".into());
    }
    Ok(path)
}

pub fn list(root: &Path, args: &Value) -> Result<Value> {
    let dir = within(root, Path::new(args["path"].as_str().unwrap_or(".")))?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        let ty = entry.file_type()?;
        let kind = if ty.is_dir() {
            if path.join("modDesc.xml").is_file() {
                "mod"
            } else {
                "directory"
            }
        } else if ty.is_file() && extension(&path, "i3d") {
            "i3d"
        } else if ty.is_file() && extension(&path, "zip") {
            "zip"
        } else {
            continue;
        };
        entries.push((path.strip_prefix(root)?.to_path_buf(), kind));
    }
    entries.sort();
    Ok(super::scene::page(
        entries.into_iter().map(|(path, kind)| json!({"path":path,"kind":kind})),
        args,
    ))
}

fn read_xml(r: impl Read) -> Result<Vec<u8>> {
    const MAX_XML: u64 = 256 << 20;
    let mut bytes = Vec::new();
    r.take(MAX_XML + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_XML {
        return Err("XML exceeds 256 MiB".into());
    }
    Ok(bytes)
}

fn archive(path: &Path) -> Result<ZipArchive<File>> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let mut seen = BTreeSet::new();
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i)?;
        if f.is_symlink()
            || f.enclosed_name().is_none()
            || f.name().contains([':', '\\'])
            || f.name()
                .trim_end_matches('/')
                .split('/')
                .any(|s| s.is_empty() || s.ends_with(['.', ' ']))
            || !seen.insert(f.name().to_lowercase())
        {
            return Err(format!("Invalid or ambiguous ZIP entry: {}", f.name()).into());
        }
    }
    Ok(zip)
}

impl Project {
    pub fn inspect(root: &Path, input: &str) -> Result<Self> {
        let mut path = within(root, Path::new(input))?;
        if path.file_name().is_some_and(|s| s.eq_ignore_ascii_case("modDesc.xml")) {
            path.pop();
            if !path.starts_with(root) {
                return Err("Mod folder is outside root".into());
            }
        }
        let (source, names, desc) = if path.is_dir() {
            let (files, _) = scene::mod_data::pack::mod_files(&path)?;
            let names = files.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
            let desc = files
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("modDesc.xml"))
                .ok_or("Expected modDesc.xml in mod folder")?;
            let xml = read_xml(File::open(within(&path, &desc.1)?)?)?;
            (Source::Folder(files), names, xml)
        } else if extension(&path, "zip") {
            let mut z = archive(&path)?;
            let names = z.file_names().map(String::from).collect::<Vec<_>>();
            let desc = names
                .iter()
                .find(|n| n.eq_ignore_ascii_case("modDesc.xml"))
                .ok_or("Expected modDesc.xml at ZIP root")?;
            let xml = read_xml(z.by_name(desc)?)?;
            (Source::Archive, names, xml)
        } else if extension(&path, "i3d") {
            let name = path.file_name().ok_or("Missing I3D filename")?.to_string_lossy().into_owned();
            return Ok(Self {
                path,
                scenes: vec![name],
                source: Source::Single,
                metadata: Value::Null,
            });
        } else {
            return Err("Expected I3D, mod folder, modDesc.xml or mod ZIP".into());
        };
        let doc = i3dxml::Document::from_bytes(&desc)?;
        if doc.tag(doc.root()) != "modDesc" {
            return Err("Invalid modDesc.xml".into());
        }
        let field = |key| doc.find(doc.root(), key).and_then(|n| doc.element_text(n));
        let metadata =
            json!({"author":field("author"),"version":field("version"),"descVersion":doc.get_raw(doc.root(),"descVersion")});
        let mut scenes: Vec<_> = names.into_iter().filter(|n| extension(Path::new(n), "i3d")).collect();
        scenes.sort();
        Ok(Self {
            path,
            scenes,
            source,
            metadata,
        })
    }

    pub fn info(&self) -> Value {
        json!({"path":self.path,"mod":self.metadata,"scenes":self.scenes})
    }

    pub fn open(&self, requested: Option<&str>, paths: PathConfig) -> Result<(String, MapDocument)> {
        let scene = match (requested, self.scenes.as_slice()) {
            (Some(s), _) if self.scenes.iter().any(|name| name == s) => s,
            (None, [s]) => s,
            _ => return Err(format!("Select one scene from inspect_project ({} I3Ds)", self.scenes.len()).into()),
        };
        let (bytes, file) = match &self.source {
            Source::Archive => (read_xml(archive(&self.path)?.by_name(scene)?)?, None),
            Source::Folder(_) => {
                let file = within(&self.path, Path::new(scene))?;
                (read_xml(File::open(&file)?)?, Some(file))
            }
            Source::Single => (read_xml(File::open(&self.path)?)?, Some(self.path.clone())),
        };
        let doc = i3dxml::Document::from_bytes(&bytes)?;
        if !doc.tag(doc.root()).eq_ignore_ascii_case("i3d") {
            return Err("Expected an I3D document".into());
        }
        let map = MapDocument::from_document(doc, file, paths);
        if map.scene_element().is_none() {
            return Err("I3D has no Scene".into());
        }
        Ok((scene.to_string(), map))
    }

    // Only scene XML commands are exposed. Avoid normal editor Save As, which may
    // also write geometry, terrain, or files referenced by untrusted XML paths.
    pub fn export(&self, root: &Path, scene: &str, map: &MapDocument, output: &str) -> Result<Value> {
        let requested = root.join(output);
        let parent = within(root, requested.parent().ok_or("Missing output folder")?)?;
        let name = requested.file_name().ok_or("Missing output name")?;
        let target = parent.join(name);
        if name.to_string_lossy().contains(':') || map.path_config().is_protected(&target) {
            return Err("Protected output path".into());
        }
        if matches!(self.source, Source::Single) {
            if !extension(&target, "i3d") || self.path.parent() != Some(parent.as_path()) {
                return Err("Use a new sibling .i3d to preserve relative file references".into());
            }
        } else if !extension(&target, "zip") {
            return Err("Mod output must be a new .zip file".into());
        }
        let xml = map.document().to_bytes()?;
        i3dxml::Document::from_bytes(&xml)?;
        let file = File::create_new(&target)?;
        let write = || -> Result<()> {
            let mut out = BufWriter::new(file);
            match &self.source {
                Source::Single => out.write_all(&xml)?,
                Source::Archive => {
                    let mut src = archive(&self.path)?;
                    src.index_for_name(scene).ok_or("Scene no longer in source archive")?;
                    let mut zip = ZipWriter::new(&mut out);
                    for i in 0..src.len() {
                        let f = src.by_index_raw(i)?;
                        if f.name() == scene {
                            zip.start_file(scene, SimpleFileOptions::default())?;
                            zip.write_all(&xml)?;
                        } else {
                            zip.raw_copy_file(f)?;
                        }
                    }
                    zip.finish()?;
                }
                Source::Folder(files) => {
                    let mut zip = ZipWriter::new(&mut out);
                    for (rel, path) in files {
                        if rel == scene {
                            zip.start_file(rel, SimpleFileOptions::default())?;
                            zip.write_all(&xml)?;
                        } else {
                            let mut input = File::open(within(&self.path, path)?)?;
                            let size = input.metadata()?.len();
                            zip.start_file(rel, SimpleFileOptions::default().large_file(size >= u32::MAX as u64))?;
                            std::io::copy(&mut input, &mut zip)?;
                        }
                    }
                    zip.finish()?;
                }
            }
            out.flush()?;
            out.get_ref().sync_all()?;
            Ok(())
        };
        if let Err(e) = write() {
            let _ = fs::remove_file(&target);
            return Err(e);
        }
        Ok(json!({"output":target,"scene":scene,"bytes":target.metadata()?.len()}))
    }
}
