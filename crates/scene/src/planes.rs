//! Terrain-Data-Planes (Density Maps `.gdm`, Info-Layer `.grle`) als bearbeitbarer Teil des Dokuments:
//! werden bei Bedarf geladen, Änderungen laufen über denselben Undo-Verlauf wie die i3d und werden beim
//! Speichern geschrieben (GDM: nur geänderte Chunks neu kodiert, der Rest bleibt byte-identisch).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use terrain::{Gdm, GdmChunkCache, Grid, Grle};

use crate::document::MapDocument;
use crate::NodeId;
use crate::SceneError;

type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlaneKind {
    /// `<DetailLayer>` (Boden, z. B. `terrainDetail`) → GDM.
    Detail,
    /// `<FoliageMultiLayer>` → GDM.
    Foliage,
    /// `<InfoLayer>` → GRLE.
    Info,
    /// Maske der prozeduralen Platzierung (`<Mask>`, Blockmaske) → PNG, 8 Bit grau.
    Mask,
}

/// Eine Kanalgruppe (`<Group name firstChannel numChannels>` mit `<Option value name>`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlaneGroup {
    pub name: String,
    pub first_channel: u32,
    pub num_channels: u32,
    pub options: Vec<(u32, String)>,
}

/// Definition einer Data Plane aus der i3d.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaneDef {
    pub kind: PlaneKind,
    /// Layer-Name (`name`-Attribut); FoliageMultiLayer haben keinen → Namen der FoliageTypes mit `+`.
    pub name: String,
    /// `densityMapId` bzw. `fileId` (Schlüssel).
    pub file_id: u32,
    /// Dateiname wie in `<File>` (meist `.png`).
    pub filename: String,
    pub num_channels: u32,
    pub type_index_channels: u32,
    pub groups: Vec<PlaneGroup>,
    /// FoliageTypes (Typindex = Position + 1).
    pub foliage_types: Vec<String>,
}

impl PlaneDef {
    /// Dateiendung auf der Platte (`.png` in der i3d → `.gdm`/`.grle`) [V mapUS].
    pub fn disk_filename(&self) -> String {
        let ext = match self.kind {
            PlaneKind::Info => "grle",
            PlaneKind::Mask => return self.filename.clone(),
            _ => "gdm",
        };
        Path::new(&self.filename).with_extension(ext).to_string_lossy().replace('\\', "/")
    }

    pub fn group(&self, name: &str) -> Option<&PlaneGroup> {
        self.groups.iter().find(|g| g.name.eq_ignore_ascii_case(name))
    }
}

/// Bilddaten einer geladenen Plane.
#[derive(Clone, Debug)]
pub enum PlaneImage {
    Gdm(Gdm),
    Grle(Grle),
    Gray(Grid<u8>),
}

impl PlaneImage {
    pub fn width(&self) -> usize {
        match self {
            PlaneImage::Gdm(g) => g.size(),
            PlaneImage::Grle(g) => g.header.width,
            PlaneImage::Gray(g) => g.width,
        }
    }
    pub fn height(&self) -> usize {
        match self {
            PlaneImage::Gdm(g) => g.size(),
            PlaneImage::Grle(g) => g.header.height,
            PlaneImage::Gray(g) => g.height,
        }
    }
    pub fn get(&self, x: usize, y: usize) -> u32 {
        match self {
            PlaneImage::Gdm(g) => g.get(x, y),
            PlaneImage::Grle(g) => g.get(x, y) as u32,
            PlaneImage::Gray(g) => g.data[y * g.width + x] as u32,
        }
    }
    pub fn set(&mut self, x: usize, y: usize, v: u32) {
        match self {
            PlaneImage::Gdm(g) => g.set(x, y, v),
            PlaneImage::Grle(g) => g.set(x, y, v as u8),
            PlaneImage::Gray(g) => g.data[y * g.width + x] = v as u8,
        }
    }
    pub fn get_bits(&self, x: usize, y: usize, first: u32, num: u32) -> u32 {
        (self.get(x, y) >> first) & terrain::grid::bit_mask(num)
    }
    pub fn set_bits(&mut self, x: usize, y: usize, first: u32, num: u32, value: u32) {
        let v = terrain::grid::set_bits_u32(self.get(x, y), first, num, value);
        self.set(x, y, v);
    }
}

pub(crate) struct LoadedPlane {
    pub def: PlaneDef,
    pub image: PlaneImage,
    pub(crate) cache: Option<GdmChunkCache>,
    /// Seit Laden/Speichern geändert.
    pub dirty: bool,
}

/// Geladene Planes eines Dokuments.
#[derive(Default)]
pub(crate) struct Planes {
    pub loaded: HashMap<u32, LoadedPlane>,
    /// Foliage-Density-Maps (Pfade) beim ersten Strukturumbau bzw. letzten Speichern; fehlt eine davon später im
    /// FoliageSystem, löscht Speichern an derselben Stelle die Datei.
    pub saved_foliage_files: Option<Vec<PathBuf>>,
}

/// Eine Änderung (Rechteck vorher/nachher), Teil eines Undo-Eintrags.
#[derive(Clone, Debug)]
pub(crate) struct PlaneDelta {
    pub file_id: u32,
    pub rect: [usize; 4],
    pub before: Vec<u32>,
    pub after: Vec<u32>,
}

impl PlaneDelta {
    fn write(&self, planes: &mut Planes, values: &[u32]) {
        let Some(p) = planes.loaded.get_mut(&self.file_id) else { return };
        let [x0, y0, w, h] = self.rect;
        for y in 0..h {
            for x in 0..w {
                p.image.set(x0 + x, y0 + y, values[y * w + x]);
            }
        }
        if let Some(c) = &mut p.cache {
            c.mark_dirty_rect(x0, y0, w, h);
        }
        p.dirty = true;
    }
    pub fn undo(&self, planes: &mut Planes) {
        self.write(planes, &self.before);
    }
    pub fn redo(&self, planes: &mut Planes) {
        self.write(planes, &self.after);
    }
}

pub(crate) fn read_rect(img: &PlaneImage, [x0, y0, w, h]: [usize; 4]) -> Vec<u32> {
    let mut v = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            v.push(img.get(x, y));
        }
    }
    v
}

impl MapDocument {
    /// Alle Data Planes des (ersten) Terrains in Dokumentreihenfolge: InfoLayer, DetailLayer, FoliageMultiLayer.
    pub fn plane_defs(&self) -> Vec<PlaneDef> {
        let Some(terrain) = self.terrain_node() else { return Vec::new() };
        let doc = self.document();
        let Some(layers) = doc.find(terrain, "Layers") else { return Vec::new() };
        let num = |n: NodeId, k: &str| doc.get(n, k).and_then(|v| v.trim().parse::<u32>().ok());
        let text = |n: NodeId, k: &str| doc.get(n, k).map(|s| s.into_owned()).unwrap_or_default();
        let groups = |n: NodeId| {
            doc.children(n)
                .filter(|&g| doc.tag(g) == "Group")
                .map(|g| PlaneGroup {
                    name: text(g, "name"),
                    first_channel: num(g, "firstChannel").unwrap_or(0),
                    num_channels: num(g, "numChannels").unwrap_or(0),
                    options: doc
                        .children(g)
                        .filter(|&o| doc.tag(o) == "Option")
                        .filter_map(|o| Some((num(o, "value")?, text(o, "name"))))
                        .collect(),
                })
                .collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        let mut push = |kind, name: String, n: NodeId, id_attr: &str, ch_attr: &str, types: Vec<String>, tic: u32| {
            let Some(file_id) = num(n, id_attr) else { return };
            let Some(f) = self.file(file_id) else { return };
            out.push(PlaneDef {
                kind,
                name,
                file_id,
                filename: f.filename.clone(),
                num_channels: num(n, ch_attr).unwrap_or(0),
                type_index_channels: tic,
                groups: groups(n),
                foliage_types: types,
            });
        };
        for n in doc.children(layers) {
            match doc.tag(n) {
                "InfoLayer" => push(PlaneKind::Info, text(n, "name"), n, "fileId", "numChannels", Vec::new(), 0),
                "DetailLayer" => push(PlaneKind::Detail, text(n, "name"), n, "densityMapId", "numDensityMapChannels", Vec::new(), 0),
                "FoliageSystem" => {
                    for m in doc.children(n).filter(|&m| doc.tag(m) == "FoliageMultiLayer") {
                        let types: Vec<String> = doc.children(m).filter(|&t| doc.tag(t) == "FoliageType").map(|t| text(t, "name")).collect();
                        let name = if types.len() <= 3 { types.join("+") } else { t!("{}+… ({} types)", types[0], types.len()) };
                        push(PlaneKind::Foliage, name, m, "densityMapId", "numChannels", types, num(m, "numTypeIndexChannels").unwrap_or(0));
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn plane_def_by_name(&self, name: &str) -> Option<PlaneDef> {
        self.plane_defs().into_iter().find(|d| d.name == name)
    }

    /// Pfad der Plane-Datei relativ zu `base`.
    fn plane_path(&self, base: &Path, def: &PlaneDef) -> PathBuf {
        self.path_config().resolve(base, &def.disk_filename())
    }

    /// Lädt die Plane (falls nicht schon geladen).
    pub fn load_plane(&mut self, file_id: u32) -> Result<()> {
        self.load_planes(&[file_id])
    }

    /// [`Self::load_plane`] für mehrere Planes, gleichzeitig gelesen. Beim ersten Fehler bleiben die übrigen geladen.
    pub fn load_planes(&mut self, file_ids: &[u32]) -> Result<()> {
        let missing: Vec<u32> = file_ids.iter().copied().filter(|id| !self.planes.loaded.contains_key(id)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        let (mut defs, base) = (self.plane_defs(), self.base_dir());
        defs.extend(self.mask_defs());
        let read = |&file_id: &u32| {
            let def = defs.iter().find(|d| d.file_id == file_id).ok_or_else(|| SceneError::Invalid(t!("no data plane with fileId {file_id}")))?;
            let path = self.plane_path(&base, def);
            let bytes = std::fs::read(&path).map_err(|e| SceneError::Io { path: path.clone(), source: e })?;
            let bad = |e: terrain::Error| SceneError::Invalid(format!("{}: {e}", path.display()));
            let (image, cache) = match def.kind {
                PlaneKind::Info => (PlaneImage::Grle(Grle::decode(&bytes).map_err(bad)?), None),
                PlaneKind::Mask => (PlaneImage::Gray(terrain::png_io::read_weight(std::io::Cursor::new(&bytes[..])).map_err(bad)?), None),
                _ => {
                    let (g, c) = Gdm::decode_with_cache(&bytes).map_err(bad)?;
                    (PlaneImage::Gdm(g), Some(c))
                }
            };
            Ok((file_id, LoadedPlane { def: def.clone(), image, cache, dirty: false }))
        };
        let read: Vec<Result<_>> = missing.par_iter().map(read).collect();
        let mut result = Ok(());
        for plane in read {
            match plane {
                Ok((id, plane)) => _ = self.planes.loaded.insert(id, plane),
                Err(e) => result = result.and(Err(e)),
            }
        }
        result
    }

    /// Geladene Plane.
    pub fn plane(&self, file_id: u32) -> Option<&PlaneImage> {
        self.planes.loaded.get(&file_id).map(|p| &p.image)
    }

    /// Geladene Planes mit ungespeicherten Änderungen (fileIds).
    pub fn dirty_planes(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.planes.loaded.iter().filter(|(_, p)| p.dirty).map(|(&k, _)| k).collect();
        v.sort_unstable();
        v
    }

    /// Ändert ein Rechteck einer Plane (lädt sie bei Bedarf) als Teil des aktuellen Undo-Schritts bzw. als
    /// eigener Schritt `label`. `f` bekommt das Bild und das (geclippte) Rechteck. Rückgabe: geänderte Pixel.
    pub fn edit_plane(&mut self, file_id: u32, label: &str, rect: [usize; 4], f: impl FnOnce(&mut PlaneImage, [usize; 4])) -> Result<usize> {
        self.load_plane(file_id)?;
        let p = self.planes.loaded.get_mut(&file_id).expect("geladen");
        let (iw, ih) = (p.image.width(), p.image.height());
        let Some(rect) = crate::terrain_edit::clip(rect, iw, ih) else { return Ok(0) };
        if self.stroke.is_some() {
            // Pinselstrich: Vorher-Zustand kachelweise, Delta erst beim Abschluss (terrain_edit)
            self.stroke_plane_tiles(file_id, rect);
        }
        let p = self.planes.loaded.get_mut(&file_id).expect("geladen");
        let before = read_rect(&p.image, rect);
        f(&mut p.image, rect);
        let after = read_rect(&p.image, rect);
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        if changed == 0 {
            return Ok(0);
        }
        if let Some(c) = &mut p.cache {
            c.mark_dirty_rect(rect[0], rect[1], rect[2], rect[3]);
        }
        p.dirty = true;
        self.changes.planes_changed.push((file_id, rect));
        if self.stroke.is_some() {
            self.revision += 1;
        } else {
            self.record_plane_edit(label, PlaneDelta { file_id, rect, before, after });
        }
        Ok(changed)
    }

    /// Schreibt geänderte Planes nach `base` (Pfade wie in der i3d). Prüft vorher alle Ziele auf Schreibschutz.
    pub(crate) fn save_planes(&mut self, base: &Path) -> Result<Vec<PathBuf>> {
        let mut written = Vec::new();
        self.encode_planes(base, |target, bytes| {
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(|e| SceneError::Io { path: dir.to_path_buf(), source: e })?;
            }
            crate::document::write_atomic(&target, &bytes)?;
            written.push(target);
            Ok(())
        })?;
        for p in self.planes.loaded.values_mut() {
            p.dirty = false;
        }
        Ok(written)
    }

    pub(crate) fn encode_planes(&mut self, base: &Path, mut emit: impl FnMut(PathBuf, Vec<u8>) -> Result<()>) -> Result<()> {
        let ids = self.dirty_planes();
        let mut targets = Vec::new();
        for id in &ids {
            let p = &self.planes.loaded[id];
            let t = self.plane_path(base, &p.def);
            if self.path_config().is_protected(&t) {
                return Err(SceneError::ProtectedPath(t));
            }
            targets.push(t);
        }
        for (id, target) in ids.iter().zip(targets) {
            let p = self.planes.loaded.get_mut(id).expect("geladen");
            let bytes = match (&p.image, &mut p.cache) {
                (PlaneImage::Gdm(g), Some(c)) => g.encode_with_cache(c),
                (PlaneImage::Gdm(g), None) => g.encode(),
                (PlaneImage::Grle(g), _) => g.encode().map_err(|e| SceneError::Invalid(format!("{}: {e}", target.display())))?,
                (PlaneImage::Gray(g), _) => {
                    let mut bytes = Vec::new();
                    terrain::png_io::write_weight(&mut bytes, g).map_err(|e| SceneError::Invalid(format!("{}: {e}", target.display())))?;
                    bytes
                }
            };
            emit(target, bytes)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_us_plane_defs() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open_with(&p, crate::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let defs = map.plane_defs();
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"farmlands") && names.contains(&"terrainDetail"));
        let fol: Vec<&PlaneDef> = defs.iter().filter(|d| d.kind == PlaneKind::Foliage).collect();
        assert_eq!(fol.len(), 4);
        assert_eq!(fol[3].foliage_types, vec!["stone".to_string()]);
        let detail = map.plane_def_by_name("terrainDetail").unwrap();
        let g = detail.group("GroundType").unwrap();
        assert_eq!((g.first_channel, g.num_channels), (0, 4));
        assert_eq!(g.options.iter().find(|o| o.0 == 2).unwrap().1, "Cultivated");
        assert!(map.plane_def_by_name("farmlands").unwrap().disk_filename().ends_with("infoLayer_farmlands.grle"));
    }
}
