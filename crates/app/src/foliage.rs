//! Foliage der geöffneten Map laden: `<FoliageSystem>` → Density Maps (GDM), Foliage-XMLs, Indexpfade der
//! `blockShape`s → shapeIds (Hintergrund-Thread). Die Shape-Dateien (`shapeSource`) lädt die [`RefLibrary`]
//! (Geometrie in die Arena, Materialien/Texturen wie bei ReferenceNodes); sobald eine Datei da ist, bekommen die
//! Gruppen ihre Meshes/Materialien ([`FoliageState::pump`]). Die Instanzen erzeugt der Renderer
//! ([`render::foliage`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use render::assets::foliage_xml::{parse_index_path, shape_source_path, FoliageXml};
use render::{
    DensityMap, FoliageDesc, FoliageGroup, FoliageLodDesc, FoliageMapLayer, FoliagePart, FoliageStateDesc, FoliageSubLayer, FoliageTypeDesc, MeshId,
};
use scene::{NodeId, FoliageSystem, MapDocument, OpenOptions, PathConfig};

use crate::references::RefLibrary;

/// Quelle einer Shape-Variante: Datei + je LOD (shapeId, viewDistance, blendOutDistance).
#[derive(Clone, Debug, PartialEq)]
pub struct GroupSource {
    pub file: PathBuf,
    pub lods: Vec<(Option<u32>, f32, f32)>,
}

/// Ergebnis des Hintergrund-Ladens.
pub struct LoadedFoliage {
    /// Gruppen noch ohne Meshes; `terrain_size` setzt der UI-Thread (aus dem Terrain).
    pub desc: FoliageDesc,
    pub sources: Vec<GroupSource>,
    pub ms: f64,
    pub warnings: Vec<String>,
}

/// Index einer Shape im Szenengraph einer i3d: erste Zahl = Wurzelknoten, dann Kindindizes.
pub fn resolve_index_path(doc: &MapDocument, path: &[u32]) -> Option<u32> {
    doc.shape_id(node_at(doc, path)?)
}

/// Node zu einem Indexpfad (erste Zahl = Wurzelknoten, dann Kindindizes).
pub fn node_at(doc: &MapDocument, path: &[u32]) -> Option<NodeId> {
    let (&root, rest) = path.split_first()?;
    rest.iter().try_fold(*doc.roots().get(root as usize)?, |n, &i| doc.children_iter(n).nth(i as usize))
}

/// Density Map als u16-Pixel (bis 16 Kanäle).
fn load_density(path: &Path, type_bits: u32) -> Result<DensityMap, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let gdm = terrain::Gdm::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = gdm.size() as u32;
    let data: Vec<u16> = match gdm.image {
        terrain::GdmImage::U8(g) => g.data.iter().map(|&v| v as u16).collect(),
        terrain::GdmImage::U16(g) => g.data,
        terrain::GdmImage::U32(_) => return Err(format!("{}: mehr als 16 Kanäle", path.display())),
    };
    Ok(DensityMap { size, data: Arc::new(data), type_bits })
}

/// Density Maps, die das Dokument schon geladen (und ggf. geändert oder neu angelegt) hat – haben Vorrang vor der Platte.
pub fn document_densities(map: &MapDocument, fs: &FoliageSystem) -> HashMap<PathBuf, DensityMap> {
    let mut out = HashMap::new();
    for ml in &fs.multi_layers {
        let (Some(id), Some(gdm)) = (ml.file_id, ml.gdm_path()) else { continue };
        let Some(scene::PlaneImage::Gdm(g)) = map.plane(id) else { continue };
        let data: Vec<u16> = match &g.image {
            terrain::GdmImage::U8(g) => g.data.iter().map(|&v| v as u16).collect(),
            terrain::GdmImage::U16(g) => g.data.clone(),
            terrain::GdmImage::U32(_) => continue,
        };
        out.insert(gdm, DensityMap { size: g.size() as u32, data: Arc::new(data), type_bits: ml.num_type_index_channels });
    }
    out
}

/// Lädt alles außer den Shape-Dateien (blockierend; im Hintergrund-Thread aufrufen). `densities`: Density Maps aus
/// dem Dokument (statt von der Platte).
pub fn load(fs: &FoliageSystem, paths: &PathConfig, densities: &HashMap<PathBuf, DensityMap>) -> LoadedFoliage {
    let t = std::time::Instant::now();
    let mut warnings = Vec::new();
    let mut sources: Vec<GroupSource> = Vec::new();
    let mut group_index: HashMap<(PathBuf, Vec<Option<u32>>), u32> = HashMap::new();
    let mut docs: HashMap<PathBuf, Option<MapDocument>> = HashMap::new();
    let mut xmls: HashMap<PathBuf, Option<FoliageXml>> = HashMap::new();
    let mut layers = Vec::new();
    for ml in &fs.multi_layers {
        let Some(gdm) = ml.gdm_path() else { continue };
        let density = match densities.get(&gdm).cloned().map_or_else(|| load_density(&gdm, ml.num_type_index_channels), Ok) {
            Ok(d) => d,
            Err(e) => {
                warnings.push(format!("Density Map {e}"));
                continue;
            }
        };
        let mut types = Vec::new();
        for ft in &ml.types {
            let Some(xml_path) = &ft.xml else {
                warnings.push(format!("FoliageType {}: keine Datei", ft.name));
                types.push(None);
                continue;
            };
            let xml = xmls.entry(xml_path.clone()).or_insert_with(|| match FoliageXml::load(xml_path) {
                Ok(x) => Some(x),
                Err(e) => {
                    warnings.push(format!("{}: {e}", xml_path.display()));
                    None
                }
            });
            let Some(xml) = xml.clone() else {
                types.push(None);
                continue;
            };
            let mut sublayers = Vec::new();
            for l in &xml.layers {
                let src = shape_source_path(xml_path, l);
                let doc = docs.entry(src.clone()).or_insert_with(|| {
                    MapDocument::open_with(&src, OpenOptions { paths: paths.clone(), load_shapes: false })
                        .map_err(|e| warnings.push(format!("{}: {e}", src.display())))
                        .ok()
                });
                let states = l
                    .states
                    .iter()
                    .map(|s| {
                        let doc = doc.as_ref()?;
                        let shapes: Vec<(f32, u32)> = s
                            .shapes
                            .iter()
                            .filter_map(|sh| {
                                let lods: Vec<(Option<u32>, f32, f32)> = sh
                                    .lods
                                    .iter()
                                    .enumerate()
                                    .map(|(i, lod)| {
                                        let (vd, bo) = l.lod_distance(lod, i);
                                        (parse_index_path(&lod.block_shape).and_then(|p| resolve_index_path(doc, &p)), vd, bo)
                                    })
                                    .collect();
                                if lods.is_empty() {
                                    return None;
                                }
                                let key = (src.clone(), lods.iter().map(|l| l.0).collect());
                                let g = *group_index.entry(key).or_insert_with(|| {
                                    sources.push(GroupSource { file: src.clone(), lods });
                                    sources.len() as u32 - 1
                                });
                                Some((sh.probability, g))
                            })
                            .collect();
                        if shapes.is_empty() {
                            return None;
                        }
                        let e = l.effective(s);
                        Some(FoliageStateDesc {
                            spacing: e.spacing,
                            width: e.size.width,
                            height: e.size.height,
                            width_variance: e.size.width_variance,
                            height_variance: e.size.height_variance,
                            horizontal_position_variance: e.size.horizontal_position_variance,
                            shapes,
                        })
                    })
                    .collect();
                sublayers.push(FoliageSubLayer { channel_offset: l.channel_offset, num_channels: l.num_channels, states });
            }
            types.push(Some(FoliageTypeDesc { name: ft.name.clone(), sublayers }));
        }
        layers.push(FoliageMapLayer { density, source: Some(gdm.clone()), types });
    }
    let groups = sources
        .iter()
        .map(|s| FoliageGroup { lods: s.lods.iter().map(|&(_, vd, bo)| FoliageLodDesc { view_distance: vd, blend_out: bo, parts: Vec::new() }).collect() })
        .collect();
    LoadedFoliage {
        desc: FoliageDesc { terrain_size: 0.0, cell_size: fs.cell_size * fs.graphics_cell_scale, layers, groups },
        sources,
        ms: t.elapsed().as_secs_f64() * 1e3,
        warnings,
    }
}

/// Lade-/Zuordnungszustand der Foliage einer geöffneten Map.
pub struct FoliageState {
    rx: Option<Receiver<LoadedFoliage>>,
    pub sources: Vec<GroupSource>,
    /// Gruppen mit (soweit geladen) Meshes/Materialien.
    pub groups: Vec<FoliageGroup>,
    /// Datei-Index in der RefLibrary je Gruppe.
    files: Vec<usize>,
    /// Gruppe vollständig zugeordnet (Datei geladen bzw. fehlgeschlagen).
    done: Vec<bool>,
    /// Platz des ersten Referenz-Materials, mit dem `groups` erstellt wurde.
    material_base: u32,
    pub types: usize,
    pub busy: bool,
}

impl FoliageState {
    /// Startet das Laden im Hintergrund (ohne FoliageSystem: nichts zu tun).
    pub fn start(map: &MapDocument, notify: impl Fn() + Send + 'static) -> FoliageState {
        let mut st = FoliageState { rx: None, sources: Vec::new(), groups: Vec::new(), files: Vec::new(), done: Vec::new(), material_base: 0, types: 0, busy: false };
        let Some(fs) = map.foliage_system().filter(|f| !f.multi_layers.is_empty()) else { return st };
        let paths = map.path_config().clone();
        let densities = document_densities(map, &fs);
        let (tx, rx) = mpsc::channel();
        let ok = std::thread::Builder::new()
            .name("foliage-loader".into())
            .spawn(move || {
                let _ = tx.send(load(&fs, &paths, &densities));
                notify();
            })
            .is_ok();
        if ok {
            st.rx = Some(rx);
            st.busy = true;
        }
        st
    }

    /// Fertiges Laden übernehmen (→ `Some(desc)` für den Renderer, Shape-Dateien bei der Bibliothek anfordern)
    /// und Gruppen zuordnen, deren Datei inzwischen geladen ist (→ `true`: Gruppen neu an den Renderer).
    /// `material_base` = Index des ersten Referenz-Materials in der Materialtabelle.
    pub fn pump(&mut self, refs: &mut RefLibrary, material_base: u32) -> (Option<FoliageDesc>, bool) {
        let mut desc = None;
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(l) => {
                    for w in &l.warnings {
                        tracing::warn!("Foliage: {w}");
                    }
                    self.types = l.desc.layers.iter().map(|x| x.types.iter().flatten().count()).sum();
                    tracing::info!(
                        "Foliage: {} Density Maps, {} Typen, {} Shape-Varianten, {} Shape-Dateien ({:.0} ms)",
                        l.desc.layers.len(),
                        self.types,
                        l.sources.len(),
                        {
                            let mut f: Vec<&PathBuf> = l.sources.iter().map(|s| &s.file).collect();
                            f.sort();
                            f.dedup();
                            f.len()
                        },
                        l.ms
                    );
                    self.files = l.sources.iter().map(|s| refs.request(&s.file)).collect();
                    self.done = vec![false; l.sources.len()];
                    self.groups = l.desc.groups.clone();
                    self.sources = l.sources;
                    desc = Some(l.desc);
                    self.rx = None;
                }
                Err(TryRecvError::Empty) => return (None, false),
                Err(TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.busy = false;
                }
            }
        }
        let mut changed = false;
        if self.material_base != material_base {
            // Die Materialtabelle der Map ist über ihre Reserve gewachsen (oder geschrumpft).
            for part in self.groups.iter_mut().flat_map(|g| &mut g.lods).flat_map(|l| &mut l.parts).filter(|p| p.material != 0) {
                part.material = part.material - self.material_base + material_base;
                changed = true;
            }
            self.material_base = material_base;
        }
        for (g, src) in self.sources.iter().enumerate() {
            if self.done[g] {
                continue;
            }
            let file = self.files[g];
            if refs.files().get(file).is_some_and(|f| matches!(f.state, crate::references::RefState::Pending)) {
                continue;
            }
            self.done[g] = true;
            changed = true;
            let Some(l) = refs.loaded(file) else { continue };
            for (lod, &(shape, _, _)) in self.groups[g].lods.iter_mut().zip(&src.lods) {
                let Some(shape) = shape else { continue };
                lod.parts = l
                    .templates
                    .iter()
                    .filter(|t| t.shape_id == shape)
                    .map(|t| FoliagePart {
                        mesh: MeshId(l.mesh_base + t.inst.mesh.0),
                        material: if t.inst.material > 0 && t.inst.material <= l.material_count { material_base + l.material_base + t.inst.material - 1 } else { 0 },
                    })
                    .collect();
            }
        }
        if self.rx.is_none() && self.done.iter().all(|&d| d) {
            self.busy = false;
        }
        (desc, changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map_us() -> Option<MapDocument> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        let map = MapDocument::open_with(&p, OpenOptions { load_shapes: false, ..Default::default() }).ok()?;
        map.resolve_path("$data/maps/mapUS/data/densityMap_fruits.gdm").is_file().then_some(map)
    }

    /// GDM-Wert → Typ/Zustand → Shape: mapUS-Wiese (Typ 3, Zustand 4 = harvestReady) zeigt auf die meadowUS-Shapes
    /// `0>4|0|2` (LOD0) bzw. `0>4|1|2`; Weizen Zustand 8 (harvestReady) auf `stage4_harvestReady`.
    #[test]
    fn map_us_value_to_type_state_shape() {
        let Some(map) = map_us() else { return };
        let fs = map.foliage_system().unwrap();
        let l = load(&fs, map.path_config(), &HashMap::new());
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.desc.layers.len(), 4);
        assert_eq!(l.desc.cell_size, 16.0);
        let fruits = &l.desc.layers[1];
        assert_eq!((fruits.density.size, fruits.density.type_bits), (4096, 6));
        let meadow = fruits.types[2].as_ref().unwrap();
        assert_eq!(meadow.name, "meadow");
        let hr = meadow.sublayers[0].states[3].as_ref().expect("Zustand 4");
        let main = &l.sources[hr.shapes[0].1 as usize];
        assert!(main.file.ends_with("meadowUS/meadowUS.i3d"));
        let doc = MapDocument::open_with(&main.file, OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let name = |sid: u32| {
            let n = doc.nodes().iter().copied().find(|&n| doc.attr(n, "shapeId").as_deref() == Some(&sid.to_string())).unwrap();
            doc.name(n)
        };
        assert_eq!(hr.shapes[0].0, 180.0);
        assert_eq!(name(main.lods[0].0.unwrap()), "harvestReady");
        assert_eq!(main.lods.iter().map(|x| (x.1, x.2)).collect::<Vec<_>>(), [(20.0, 2.0), (80.0, 2.0)]);
        let wheat = fruits.types[6].as_ref().unwrap();
        let w8 = wheat.sublayers[0].states[7].as_ref().unwrap();
        let ws = &l.sources[w8.shapes[0].1 as usize];
        let wdoc = MapDocument::open_with(&ws.file, OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let wn = wdoc.nodes().iter().copied().find(|&n| wdoc.attr(n, "shapeId").map(|s| s.parse::<u32>().ok()) == Some(ws.lods[0].0)).unwrap();
        assert_eq!(wdoc.name(wn), "stage4_harvestReady");
        assert!((w8.spacing[0] - 1.0 / 2.2).abs() < 1e-6 && w8.width == 1.3);
        // Zustand 1 (invisible) hat keine Shapes
        assert!(wheat.sublayers[0].states[0].is_none());
        // Pixelwert-Zerlegung über die Density Map: Wiese in mapUS (Welt 443, −338 → Texel)
        let px = |x: f32, z: f32| fruits.density.get(((x + 1024.0) * 2.0) as u32, ((z + 1024.0) * 2.0) as u32);
        let v = px(443.0, -338.0);
        assert_eq!((v & 63, v >> 6), (3, 4), "Wiese, harvestReady");
        // alle Gruppen lösen ihre shapeIds auf
        assert!(l.sources.iter().all(|s| s.lods.iter().all(|x| x.0.is_some())));
    }

    /// Alpha-Maske der Foliage (fruitGrowthFoliageShader): LOD0 schneidet über `alphaMap` aus (Ausschnitt, nicht
    /// deckende Quads), objektiv wie bei den Bäumen: unter den Dreiecks-Schwerpunkten der Halme ist die Maske deutlich
    /// öfter deckend als im Mittel. LOD1 (`BILLBOARD`): 8 Ansichten nebeneinander, jede Kachel enthält die Pflanze.
    #[test]
    fn map_us_foliage_alpha_masks() {
        use crate::textures::{material_desc, shader_render, ShaderCache, TexSource};
        use render::assets::{self, LoadOptions};
        use render::{AlphaSource, MaterialPass, TextureId};
        let Some(map) = map_us() else { return };
        let cache = ShaderCache::default();
        for (file, lod0_mat, lod1_mat, seasonal) in [
            ("$data/foliage/meadow/meadowUS/meadowUS.i3d", "meadowUS_mat", "grassHarvestReadyLOD_mat", true),
            ("$data/foliage/wheat/wheat.i3d", "wheatStage04_mat", "wheatStage04LOD1_mat", false),
            ("$data/foliage/sunflower/sunflower.i3d", "sunflowerStage05_mat", "sunflowerStage05LOD1_mat", false),
            ("$data/foliage/decoBush/decoBush.i3d", "decoBush_mat", "decoBushSmallLOD_mat", true),
        ] {
            let path = map.resolve_path(file);
            let doc = MapDocument::open(&path).unwrap();
            let fileof = |fid: u32| doc.file(fid).map(|f| (f.filename.clone(), f.path.clone()));
            let all = |src: &TexSource, _: bool| match src {
                TexSource::File(fid) => Some((TextureId(*fid), false)),
                TexSource::Path(_) => Some((TextureId(9999), false)),
            };
            for (mname, bb) in [(lod0_mat, false), (lod1_mat, true)] {
                let m = doc.materials().iter().find(|m| m.name == mname).unwrap_or_else(|| panic!("{file}: {mname}"));
                let ms = cache.material_shader(m, &fileof).expect("Custom-Shader");
                let sr = shader_render(&ms, &|s| doc.resolve_path(s));
                let d = material_desc(m, Some(&sr), &all);
                assert_eq!(d.family, render::assets::shader_xml::ShaderFamily::FruitGrowthFoliage, "{file} {}", m.name);
                assert_eq!(d.pass(), MaterialPass::Cutout, "{file} {}", m.name);
                assert_eq!(d.foliage_billboard, bb, "{file} {}", m.name);
                assert_eq!(d.alpha_source, if seasonal { AlphaSource::SeasonalMask } else { AlphaSource::MaskRed }, "{file} {}", m.name);
                assert!(!d.flip_backface_normal);
                // Maske laden
                let mask_fid = d.mask.unwrap().0;
                let tex = assets::load_texture(&assets::resolve_texture_path(&doc.file(mask_fid).unwrap().path).unwrap(), &LoadOptions { max_size: 1024 }).unwrap();
                let px = tex.decode_level(0).unwrap();
                let (w, h) = (tex.width as usize, tex.height as usize);
                let a = |g: [f32; 2]| {
                    let x = ((g[0].rem_euclid(1.0)) * w as f32) as usize;
                    let y = ((g[1].rem_euclid(1.0)) * h as f32) as usize;
                    let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
                    if seasonal { (px[i] as f32 + px[i + 1] as f32) / 255.0 } else { px[i] as f32 / 255.0 }
                };
                // Shapes mit diesem Material
                let mid = m.material_id;
                let shape_ids: Vec<u32> = doc
                    .nodes()
                    .iter()
                    .filter(|&&n| doc.attr(n, "materialIds").and_then(|v| i3dxml::id_list(&v).next().flatten()) == Some(mid))
                    .filter_map(|&n| doc.attr(n, "shapeId")?.parse().ok())
                    .collect();
                let mesh = doc.shapes().unwrap().meshes().find(|s| shape_ids.contains(&s.id)).unwrap_or_else(|| panic!("{file} {}", m.name));
                let uvs = mesh.uvs[0].as_deref().unwrap();
                if !bb {
                    let idx = mesh.absolute_indices();
                    let tris = idx.len() / 3;
                    // Anteil deckender Maske über die Dreiecksflächen (Schwerpunkt + 9 Punkte je Dreieck)
                    let covered = |flip: bool| {
                        let bary = [[1.0, 1.0, 1.0], [4.0, 1.0, 1.0], [1.0, 4.0, 1.0], [1.0, 1.0, 4.0], [2.0, 2.0, 1.0], [2.0, 1.0, 2.0], [1.0, 2.0, 2.0], [6.0, 2.0, 1.0], [1.0, 6.0, 2.0], [2.0, 1.0, 6.0]];
                        let (mut hit, mut n) = (0, 0);
                        for t in idx.chunks_exact(3) {
                            for b in &bary {
                                let s: f32 = b.iter().sum();
                                let c = [0, 1].map(|k| (0..3).map(|j| uvs[t[j] as usize][k] * b[j]).sum::<f32>() / s);
                                hit += (a(if flip { render::geometry::gpu_uv(c) } else { c }) >= 0.5) as u32;
                                n += 1;
                            }
                        }
                        hit as f32 / n as f32
                    };
                    let overall = (0..w * h).filter(|&i| a([(i % w) as f32 / w as f32, (i / w) as f32 / h as f32]) >= 0.5).count() as f32 / (w * h) as f32;
                    let (frac, unflipped) = (covered(true), covered(false));
                    eprintln!(
                        "{} ({}): {tris} Dreiecke, {:.1} % der Dreiecksfläche deckend (ohne V-Umkehr {:.1} %), Maske {:.1} %",
                        m.name,
                        mesh.name,
                        frac * 100.0,
                        unflipped * 100.0,
                        overall * 100.0
                    );
                    // Wiese (feine Halme): eindeutig, auch gegen die V-Umkehr. Weizen-/Sonnenblumen-Karten sind große
                    // Rechtecke um ganze Halmbüschel – dort trägt die Fläche nur schwach, die Orientierung entscheidet
                    // sie nicht (gleiche Konvention wie alle anderen Texturen).
                    assert!(frac > 1.25 * overall, "{} {frac} vs {overall}", m.name);
                    if seasonal {
                        assert!(frac > 1.5 * overall && frac > 1.5 * unflipped, "{} {frac} vs {overall} / {unflipped}", m.name);
                    }
                } else {
                    // Quad-UV deckt genau eine Kachel (1/8 der Breite); jede der 8 Kacheln enthält die Pflanze
                    let (u0, u1) = uvs.iter().fold((f32::MAX, f32::MIN), |(a, b), uv| (a.min(uv[0]), b.max(uv[0])));
                    let (v0, v1) = uvs.iter().fold((f32::MAX, f32::MIN), |(a, b), uv| (a.min(uv[1]), b.max(uv[1])));
                    assert!(u0 >= -0.01 && u1 <= 0.126, "{} u {u0}..{u1}", m.name);
                    let mut cov = Vec::new();
                    for tile in 0..8 {
                        let mut n = 0;
                        let mut hit = 0;
                        for sy in 0..32 {
                            for sx in 0..16 {
                                let uv = [u0 + (u1 - u0) * (sx as f32 + 0.5) / 16.0 + tile as f32 / 8.0, v0 + (v1 - v0) * (sy as f32 + 0.5) / 32.0];
                                let g = render::geometry::gpu_uv(uv); // Maske/alphaMap: volle UV
                                n += 1;
                                hit += (a(g) >= 0.5) as u32;
                            }
                        }
                        cov.push(hit as f32 / n as f32);
                    }
                    eprintln!("{} ({}): Kacheln deckend {:?}", m.name, mesh.name, cov.iter().map(|c| (c * 100.0).round()).collect::<Vec<_>>());
                    assert!(cov.iter().all(|&c| c > 0.03 && c < 0.95), "{} {cov:?}", m.name);
                }
            }
        }
    }

    /// Kamera-Flug über mapUS (Wiese → Sonnenblumenfeld, 1 m pro Frame ≈ 60 m/s bei 60 FPS): je Frame Zellen
    /// nachführen + Sichtbarkeitsliste; kein Frame darf die CPU lange blockieren (Ruckler), die Zellen holen auf,
    /// und jede Instanz steht auf der gerenderten Terrainhöhe. Laufzeit ~2 s (Release):
    /// `cargo test -p app --release foliage_flight -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn map_us_foliage_flight() {
        use render::foliage::FoliageField;
        use render::glam::{Mat4, Vec3};
        let Some(map) = map_us() else { return };
        let terrain = crate::loader::load_terrain(&map).unwrap().unwrap();
        let mut l = load(&map.foliage_system().unwrap(), map.path_config(), &HashMap::new());
        l.desc.terrain_size = (terrain.width - 1) as f32 * terrain.units_per_pixel;
        for g in &mut l.desc.groups {
            for lod in &mut g.lods {
                lod.parts = vec![FoliagePart { mesh: MeshId(0), material: 1 }];
            }
        }
        let mut f = FoliageField::new(l.desc);
        let (a, b) = (Vec3::new(912.0, 55.0, -40.0), Vec3::new(530.0, 73.0, -600.0));
        let steps = a.distance(b) as usize;
        let (mut worst_upd, mut worst_vis, mut total) = (0f64, 0f64, 0f64);
        let (mut e, mut d, mut p) = (Vec::new(), Vec::new(), Vec::new());
        let mut max_vis = 0;
        for i in 0..=steps {
            let cam = a.lerp(b, i as f32 / steps as f32);
            let dir = (b - a).normalize() - Vec3::Y * 0.2;
            let vp = render::perspective_reverse_z(60f32.to_radians(), 1.6, 0.1) * Mat4::look_to_rh(cam, dir, Vec3::Y);
            let fr = render::Frustum::from_view_proj(vp);
            let t = std::time::Instant::now();
            f.update_cells(&terrain, cam, 1.0);
            let u = t.elapsed().as_secs_f64() * 1e3;
            let t = std::time::Instant::now();
            f.build_visible(&fr, cam, 1.0, &|_| true, &mut e, &mut d, &mut p);
            let v = t.elapsed().as_secs_f64() * 1e3;
            if i > 0 {
                worst_upd = worst_upd.max(u);
            }
            worst_vis = worst_vis.max(v);
            total += u + v;
            max_vis = max_vis.max(e.len());
        }
        eprintln!(
            "{steps} Frames: Zellen max {worst_upd:.2} ms (erster Frame ohne Budgetgrenze ausgenommen), Sichtbarkeit max {worst_vis:.2} ms, Ø {:.2} ms; {} Zellen, {} Instanzen, max {max_vis} sichtbar, {} ausstehend",
            total / steps as f64,
            f.cells.len(),
            f.instance_count(),
            f.pending
        );
        // Budget 4 ms + eine Zelle; Sichtbarkeit wenige ms
        assert!(worst_upd < 12.0 && worst_vis < 8.0, "{worst_upd} / {worst_vis}");
        // nach ein paar ruhigen Frames ist alles erzeugt
        for _ in 0..50 {
            f.update_cells(&terrain, b, 1.0);
        }
        assert_eq!(f.pending, 0);
        // Höhe = gerenderte Terrainoberfläche
        let mut n = 0;
        for c in f.cells.values() {
            for inst in &c.instances {
                let h = terrain.surface_height_local(inst.pos[0], inst.pos[2], 1).unwrap();
                assert!((inst.pos[1] - h).abs() < 1e-3);
                n += 1;
            }
        }
        // Sonnenblumenfeld: Typ 13 Zustand 7 ⇒ Dichte des Zustands (numBlocksPerUnit) im Feldinneren
        let st = f.desc.layers[1].types[12].as_ref().unwrap().sublayers[0].states[6].clone().unwrap();
        // Feld ist ein Labyrinth (Wege ohne Pflanzen): Soll = Dichte × Anteil der Sonnenblumen-Texel
        let dm = &f.desc.layers[1].density;
        let (mut sun, mut all) = (0, 0);
        for z in 0..32 {
            for x in 0..32 {
                let v = dm.get(((530.0 - 8.0 + 1024.0) * 2.0) as u32 + x, ((-600.0 - 8.0 + 1024.0) * 2.0) as u32 + z);
                sun += (v == 13 | (7 << 6)) as u32;
                all += 1;
            }
        }
        let want = sun as f32 / all as f32 / (st.spacing[0] * st.spacing[1]);
        let inside = f.cells.values().flat_map(|c| &c.instances).filter(|i| (i.pos[0] - 530.0).abs() < 8.0 && (i.pos[2] + 600.0).abs() < 8.0).count() as f32 / 256.0;
        eprintln!("{n} Instanzen geprüft; Sonnenblumen {inside:.2}/m² (Soll {want:.2})");
        assert!((inside / want - 1.0).abs() < 0.1, "{inside} vs {want}");
    }
}
