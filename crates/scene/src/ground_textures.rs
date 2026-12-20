//! Bodentexturen des Terrains verwalten (Fenster „Ground Textures“, Python `ge.*GroundTexture*`).
//!
//! Eine *Bodentextur* ist, was der Nutzer malt: ein `<CombinedLayer>` mit seinen Varianten (`grass01;grass02`, bis zu
//! vier) oder ein einzelner `<Layer>`, der zu keinem CombinedLayer gehört. Jeder `<Layer>` hat eine eigene
//! Weight-Map (`weightMapId`).
//!
//! - **Anlegen** hängt die neuen `<Layer>` hinter den letzten vorhandenen (bestehende Layer-Indizes bleiben gleich)
//!   und legt je Layer eine leere Weight-Map an (geschrieben beim Speichern).
//! - **Löschen** entfernt die `<Layer>`, ihre CombinedLayer und Weight-`<File>`s. Die Layer-Indizes in den gepackten
//!   Weights rücken nach; Flächen der gelöschten Layer gehen auf die Ersatz-Textur (bei mehreren Varianten in
//!   Rauschflecken wie beim Malen). Die Weight-Datei verschwindet beim nächsten Speichern an derselben Stelle.
//!
//! Beides ist ein Undo-Schritt (XML + vollständiger Weight-Zustand, siehe `terrain_edit::WeightLayout`).

use std::sync::Arc;

use glam::Vec2;
use terrain::weights::{PackedWeights, FALLBACK_INDEX, SLOTS};

use crate::brush::{variant, RasterMap};
use crate::document::MapDocument;
use crate::terrain_edit::{RasterDelta, WeightLayout};
use crate::terrain_layers::TerrainLayers;
use crate::{Command, NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Höchstzahl Varianten eines CombinedLayers (GE: bis zu vier).
pub const MAX_VARIANTS: usize = 4;

/// Eine Bodentextur (Eintrag der Liste).
#[derive(Clone, Debug, PartialEq)]
pub struct GroundTexture {
    /// Name des CombinedLayers bzw. des einzelnen Layers.
    pub name: String,
    /// Index in [`TerrainLayers::combined`] (`None` = einzelner Layer).
    pub combined: Option<usize>,
    /// Layer-Indizes (Varianten), unbekannte Namen ausgelassen.
    pub layers: Vec<usize>,
}

impl TerrainLayers {
    /// CombinedLayer in Dokumentreihenfolge, danach Layer ohne CombinedLayer.
    pub fn ground_textures(&self) -> Vec<GroundTexture> {
        let mut used = vec![false; self.layers.len()];
        let mut out = Vec::new();
        for (ci, c) in self.combined.iter().enumerate() {
            let layers: Vec<usize> = c.layers.iter().filter_map(|n| self.index_of(n)).collect();
            for &l in &layers {
                used[l] = true;
            }
            out.push(GroundTexture { name: c.name.clone(), combined: Some(ci), layers });
        }
        for (i, l) in self.layers.iter().enumerate().filter(|(i, _)| !used[*i]) {
            out.push(GroundTexture { name: l.name.clone(), combined: None, layers: vec![i] });
        }
        out
    }
}

/// Ein neuer `<Layer>`: Texturen als i3d-Dateinamen (`$data/…` oder relativ zur i3d) und weitere Attribute
/// (`unitSize`, `blendContrast`, `attributes`, …; `name`, Datei-Ids und `weightMapId` werden ignoriert).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewLayer {
    pub name: String,
    pub diffuse: Option<String>,
    pub normal: Option<String>,
    pub height: Option<String>,
    pub displacement: Option<String>,
    pub attrs: Vec<(String, String)>,
}

/// Neue Bodentextur: mehrere Layer werden immer als CombinedLayer `name` angelegt, ein einzelner nur mit `combined`.
#[derive(Clone, Debug, PartialEq)]
pub struct NewGroundTexture {
    pub name: String,
    pub combined: bool,
    pub noise_frequency: f32,
    pub layers: Vec<NewLayer>,
}

/// Datei-Attribute eines `<Layer>` (Attribut, Anzeigename).
pub const LAYER_FILE_ATTRS: [(&str, &str); 4] =
    [("detailMapId", "Diffuse"), ("normalMapId", "Normal"), ("heightMapId", "Height"), ("displacementMapId", "Displacement")];

/// Standardwerte neuer Layer ohne Vorlage (wie die meisten FS25-Basegame-Layer).
pub const DEFAULT_LAYER_ATTRS: [(&str, &str); 8] = [
    ("unitSize", "2"),
    ("displacementMaxHeight", "0.25"),
    ("blendContrast", "0.2"),
    ("porosityAtZeroRoughness", "0.9"),
    ("porosityAtFullRoughness", "1"),
    ("firmness", "1"),
    ("viscosity", "1"),
    ("firmnessWet", "1"),
];

/// Neuer Layername aus `base`: Buchstaben, Ziffern und `_`, nie leer.
pub fn sanitize_name(base: &str) -> String {
    let s: String = base.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if s.is_empty() { "layer".into() } else { s }
}

impl MapDocument {
    fn layers_element(&self) -> Result<NodeId> {
        let t = self.terrain_node().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain.".into()))?;
        self.document().find(t, "Layers").ok_or_else(|| SceneError::Invalid("Das Terrain hat keine <Layers>.".into()))
    }

    /// Texel je Layer mit Gewicht > 0 (gepackte Weights, Top-4). `None`, solange keine Weights geladen sind.
    pub fn terrain_layer_usage(&self) -> Option<Vec<u64>> {
        let p = self.terrain_weights()?;
        let n = self.terrain_layers().map_or(0, |l| l.layers.len());
        let mut out = vec![0u64; n];
        for (idx, wt) in p.indices.iter().zip(&p.weights) {
            for s in 0..SLOTS {
                if wt[s] > 0 && idx[s] != FALLBACK_INDEX {
                    if let Some(c) = out.get_mut(idx[s] as usize) {
                        *c += 1;
                    }
                }
            }
        }
        Some(out)
    }

    /// `base` oder `base_2`, `base_3`, … – frei unter Layer- und CombinedLayer-Namen.
    pub fn unique_layer_name(&self, base: &str, taken: &[String]) -> String {
        let l = self.terrain_layers().unwrap_or_default();
        let used = |n: &str| {
            l.layers.iter().any(|x| x.name.eq_ignore_ascii_case(n))
                || l.combined.iter().any(|x| x.name.eq_ignore_ascii_case(n))
                || taken.iter().any(|t| t.eq_ignore_ascii_case(n))
        };
        let base = sanitize_name(base);
        if !used(&base) {
            return base;
        }
        (2..).map(|i| format!("{base}_{i}")).find(|n| !used(n)).expect("unendlich")
    }

    /// Ordner neuer Weight-Maps: wie die erste vorhandene (`$data/maps/x/data/`), sonst `data/` neben der i3d.
    fn weight_dir(&self) -> String {
        let doc = self.document();
        let first = self.layers_element().ok().and_then(|ls| {
            doc.children(ls)
                .filter(|&c| doc.tag(c) == "Layer")
                .find_map(|c| doc.get(c, "weightMapId")?.trim().parse::<u32>().ok().and_then(|id| self.file(id)).map(|f| f.filename.clone()))
        });
        match first.as_deref().and_then(|f| f.rfind('/')) {
            Some(i) => first.unwrap()[..=i].to_string(),
            None => "data/".into(),
        }
    }

    /// Legt eine Bodentextur an (ein Undo-Schritt). Rückgabe: Indizes der neuen Layer.
    pub fn add_ground_texture(&mut self, tex: &NewGroundTexture) -> Result<Vec<usize>> {
        if tex.layers.is_empty() || tex.layers.len() > MAX_VARIANTS {
            return Err(SceneError::Invalid(format!("Eine Bodentextur braucht 1–{MAX_VARIANTS} Layer.")));
        }
        let layers_el = self.layers_element()?;
        let before_layers = self.terrain_layers().unwrap_or_default();
        let first_new = before_layers.layers.len();
        if first_new + tex.layers.len() > terrain::weights::MAX_LAYERS {
            return Err(SceneError::Invalid(format!("Höchstens {} Layer möglich.", terrain::weights::MAX_LAYERS)));
        }
        // Weights: vorhandene erweitern; ohne Layer leere Weights in Heightmap-Größe anlegen.
        let before = self.weight_layout();
        let packed = match &before {
            Some(l) => l.packed.clone(),
            None if first_new == 0 => {
                let (w, h) = self.heightmap().map(|g| (g.width.saturating_sub(1).max(1), g.height.saturating_sub(1).max(1))).ok_or_else(|| {
                    SceneError::Invalid("Heightmap noch nicht geladen".into())
                })?;
                Arc::new(empty_weights(w, h))
            }
            None => return Err(SceneError::Invalid("Die Weight-Maps werden noch geladen.".into())),
        };
        let mut names: Vec<String> = Vec::new();
        for l in &tex.layers {
            let n = self.unique_layer_name(&l.name, &names);
            names.push(n);
        }
        let combined_name = (tex.combined || tex.layers.len() > 1).then(|| self.unique_layer_name(&tex.name, &names));
        let dir = self.weight_dir();
        let doc = self.document();
        let elems: Vec<NodeId> = doc.children(layers_el).collect();
        let layer_at = elems.iter().rposition(|&c| doc.tag(c) == "Layer").map_or_else(
            || elems.iter().position(|&c| doc.tag(c) != "LayerAttributes").unwrap_or(elems.len()),
            |i| i + 1,
        );
        let combined_at = elems.iter().rposition(|&c| doc.tag(c) == "CombinedLayer").map(|i| i + 1 + tex.layers.len());
        let label = format!("Bodentextur {} anlegen", combined_name.as_deref().unwrap_or(&names[0]));
        self.begin_transaction(&label);
        let result = (|| -> Result<()> {
            for (k, (l, name)) in tex.layers.iter().zip(&names).enumerate() {
                let mut attrs = vec![("name".to_string(), name.clone())];
                let given = |key: &str| l.attrs.iter().any(|(a, _)| a == key);
                for (a, v) in &l.attrs {
                    if a != "name" && a != "weightMapId" && !LAYER_FILE_ATTRS.iter().any(|f| f.0 == a) {
                        attrs.push((a.clone(), v.clone()));
                    }
                }
                for (a, v) in DEFAULT_LAYER_ATTRS {
                    if !given(a) {
                        attrs.push((a.into(), v.into()));
                    }
                }
                let out = self.execute(Command::CreateNode { parent: Some(layers_el), index: Some(layer_at + k), tag: "Layer".into(), attrs })?;
                let node = out.created.ok_or_else(|| SceneError::Invalid("Layer nicht angelegt".into()))?;
                let files = [&l.diffuse, &l.normal, &l.height, &l.displacement];
                for ((attr, _), file) in LAYER_FILE_ATTRS.iter().zip(files) {
                    if let Some(f) = file.as_ref().filter(|f| !f.is_empty()) {
                        self.execute(Command::SetFileRef { node, attr: (*attr).into(), filename: Some(f.clone()) })?;
                    }
                }
                let weight = self.unique_weight_filename(&dir, name);
                self.execute(Command::SetFileRef { node, attr: "weightMapId".into(), filename: Some(weight) })?;
            }
            if let Some(cn) = &combined_name {
                let at = combined_at.unwrap_or(layer_at + tex.layers.len());
                let attrs = vec![
                    ("name".to_string(), cn.clone()),
                    ("layers".to_string(), names.join(";")),
                    ("noiseFrequency".to_string(), fmt_num(tex.noise_frequency)),
                ];
                self.execute(Command::CreateNode { parent: Some(layers_el), index: Some(at), tag: "CombinedLayer".into(), attrs })?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.cancel_transaction();
            return Err(e);
        }
        let (w, h) = (packed.width, packed.height);
        let mut dirty = before.as_ref().map(|l| l.dirty.clone()).unwrap_or_default();
        dirty.resize(first_new, None);
        dirty.extend(std::iter::repeat_n(Some([0, 0, w, h]), tex.layers.len()));
        let touched = before.as_ref().map(|l| l.touched.clone()).unwrap_or_else(|| vec![0; (w * h).div_ceil(64)]);
        let after = Arc::new(WeightLayout { packed, dirty, touched });
        self.set_weight_layout(Some(&after));
        self.record_raster_edit(&label, RasterDelta::WeightLayout { before, after: Some(after) });
        self.commit_transaction();
        Ok((first_new..first_new + tex.layers.len()).collect())
    }

    fn unique_weight_filename(&self, dir: &str, name: &str) -> String {
        let taken = |f: &str| self.files().iter().any(|x| x.filename.eq_ignore_ascii_case(f)) || self.resolve_path(f).exists();
        let first = format!("{dir}{name}_weight.png");
        if !taken(&first) {
            return first;
        }
        (2..).map(|i| format!("{dir}{name}_{i}_weight.png")).find(|f| !taken(f)).expect("unendlich")
    }

    /// Löscht die Layer `remove` (Indizes) samt ihrer CombinedLayer-Einträge und Weight-`<File>`s. Ihre Flächen gehen
    /// auf `replacement` (Layer-Indizes vor dem Löschen, Varianten in Rauschflecken; leer = Standard-Layer).
    /// Rückgabe: umverteilte Texel.
    pub fn delete_ground_texture(&mut self, remove: &[usize], replacement: &[usize]) -> Result<u64> {
        let layers = self.terrain_layers().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain.".into()))?;
        let n = layers.layers.len();
        if remove.is_empty() || remove.iter().any(|&i| i >= n) {
            return Err(SceneError::Invalid("Unbekannter Layer".into()));
        }
        if replacement.iter().any(|r| *r >= n || remove.contains(r)) {
            return Err(SceneError::Invalid("Die Ersatz-Textur darf nicht gelöscht werden.".into()));
        }
        let before = self.weight_layout();
        if before.is_none() && self.rasters_pending() {
            return Err(SceneError::Invalid("Die Weight-Maps werden noch geladen.".into()));
        }
        // Neue Indizes
        let mut map = vec![None; n];
        let mut next = 0u8;
        for (i, m) in map.iter_mut().enumerate() {
            if !remove.contains(&i) {
                *m = Some(next);
                next += 1;
            }
        }
        let targets: Vec<u8> = replacement.iter().map(|&r| map[r].expect("nicht gelöscht")).collect();
        let removed_names: Vec<String> = remove.iter().map(|&i| layers.layers[i].name.clone()).collect();
        let label = match layers.ground_textures().iter().find(|g| !g.layers.is_empty() && g.layers.iter().all(|l| remove.contains(l))) {
            Some(g) if g.layers.len() == remove.len() => format!("Bodentextur {} löschen", g.name),
            _ => format!("{} Layer löschen", remove.len()),
        };
        // Weights umnummerieren
        let mut moved = 0u64;
        let after = match &before {
            Some(b) => {
                let geo = self.terrain_geo();
                let mut packed: PackedWeights = (*b.packed).clone();
                let rm = geo.map(|g| RasterMap::texels(g, packed.width, packed.height));
                let seed = replacement.first().map_or(0, |&l| l as u32 * 7919 + 17);
                let mut touched = b.touched.clone();
                let mut bbox: Option<[usize; 4]> = None;
                let w = packed.width;
                for i in 0..packed.indices.len() {
                    let (idx, wt) = (packed.indices[i], packed.weights[i]);
                    // Schneller Pfad: kein Slot ändert seinen Index
                    if (0..SLOTS).all(|s| wt[s] == 0 || idx[s] == FALLBACK_INDEX || map.get(idx[s] as usize).copied().flatten() == Some(idx[s])) {
                        continue;
                    }
                    let mut hit = false;
                    let mut out = [(0u8, 0u16); SLOTS];
                    let mut len = 0;
                    for s in 0..SLOTS {
                        if wt[s] == 0 || idx[s] == FALLBACK_INDEX || idx[s] as usize >= n {
                            continue;
                        }
                        let target = match map[idx[s] as usize] {
                            Some(t) => Some(t),
                            None => {
                                hit = true;
                                (!targets.is_empty()).then(|| {
                                    let (x, y) = (i % w, i / w);
                                    let pos = rm.as_ref().map_or(Vec2::new(x as f32, y as f32), |m| m.pos(x, y));
                                    targets[variant(pos, targets.len(), seed)]
                                })
                            }
                        };
                        let Some(t) = target else { continue };
                        match out[..len].iter_mut().find(|(l, _)| *l == t) {
                            Some(e) => e.1 += wt[s] as u16,
                            None => {
                                out[len] = (t, wt[s] as u16);
                                len += 1;
                            }
                        }
                    }
                    let (mut ni, mut nw) = ([0u8; SLOTS], [0u8; SLOTS]);
                    if len == 0 {
                        (ni[0], nw[0]) = (FALLBACK_INDEX, 255);
                    } else {
                        out[..len].sort_by(|a, b| b.1.cmp(&a.1));
                        for (s, (l, v)) in out[..len].iter().enumerate() {
                            (ni[s], nw[s]) = (*l, (*v).min(255) as u8);
                        }
                    }
                    packed.indices[i] = ni;
                    packed.weights[i] = nw;
                    if hit {
                        moved += 1;
                        touched[i / 64] |= 1 << (i % 64);
                        let (x, y) = (i % w, i / w);
                        bbox = Some(crate::terrain_edit::union(bbox, [x, y, 1, 1]));
                    }
                }
                let mut dirty: Vec<Option<[usize; 4]>> =
                    b.dirty.iter().enumerate().filter(|(i, _)| !remove.contains(i)).map(|(_, d)| *d).collect();
                dirty.resize(n - remove.len(), None);
                if let Some(r) = bbox {
                    for &t in &targets {
                        let d = &mut dirty[t as usize];
                        *d = Some(crate::terrain_edit::union(*d, r));
                    }
                }
                recount(&mut packed, n - remove.len());
                Some(Arc::new(WeightLayout { packed: Arc::new(packed), dirty, touched }))
            }
            None => None,
        };
        // XML
        let doc = self.document();
        let layers_el = layers.element.expect("Layer vorhanden");
        let mut cmds = Vec::new();
        for c in &layers.combined {
            let Some(node) = c.node else { continue };
            let keep: Vec<&String> = c.layers.iter().filter(|l| !removed_names.contains(l)).collect();
            if keep.is_empty() {
                cmds.push(Command::DeleteNode { node });
            } else if keep.len() != c.layers.len() {
                let v = keep.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(";");
                cmds.push(Command::SetAttribute { node, name: "layers".into(), value: Some(v) });
            }
        }
        // Weight-Files, die sonst kein Layer benutzt
        let weight_id = |c: NodeId| doc.get(c, "weightMapId").and_then(|v| v.trim().parse::<u32>().ok());
        let all: Vec<NodeId> = doc.children(layers_el).filter(|&c| doc.tag(c) == "Layer").collect();
        let mut file_nodes = Vec::new();
        for &i in remove {
            let node = layers.layers[i].node.expect("aus dem Dokument");
            cmds.push(Command::DeleteNode { node });
            let Some(id) = weight_id(node) else { continue };
            let shared = all.iter().any(|&o| o != node && !remove.iter().any(|&r| layers.layers[r].node == Some(o)) && weight_id(o) == Some(id));
            if !shared {
                if let Some(f) = self.file_element(id) {
                    if !file_nodes.contains(&f) {
                        file_nodes.push(f);
                    }
                }
            }
        }
        cmds.extend(file_nodes.into_iter().map(|node| Command::DeleteNode { node }));
        self.begin_transaction(&label);
        for c in cmds {
            if let Err(e) = self.execute(c) {
                self.cancel_transaction();
                return Err(e);
            }
        }
        if before.is_some() {
            self.set_weight_layout(after.as_deref());
            self.record_raster_edit(&label, RasterDelta::WeightLayout { before, after });
        } else {
            self.changes.terrain_layers_changed = true;
        }
        self.commit_transaction();
        Ok(moved)
    }

    /// Weights werden erwartet (Layer vorhanden), sind aber noch nicht angehängt.
    fn rasters_pending(&self) -> bool {
        self.terrain_layers().is_some_and(|l| !l.layers.is_empty())
    }

    /// `<File fileId=id>`-Element.
    fn file_element(&self, id: u32) -> Option<NodeId> {
        let doc = self.document();
        let files = doc.find(doc.root(), "Files")?;
        doc.children(files).find(|&f| doc.tag(f) == "File" && doc.get(f, "fileId").and_then(|v| v.trim().parse::<u32>().ok()) == Some(id))
    }
}

/// Leere Weights (alle Texel → Standard-Layer).
fn empty_weights(w: usize, h: usize) -> PackedWeights {
    PackedWeights {
        width: w,
        height: h,
        indices: vec![[FALLBACK_INDEX, 0, 0, 0]; w * h],
        weights: vec![[0; SLOTS]; w * h],
        stats: Default::default(),
    }
}

/// Abdeckung und Layer je Texel neu zählen (Statistik der gepackten Weights).
fn recount(p: &mut PackedWeights, layers: usize) {
    let mut coverage = vec![0u64; layers];
    let mut per = vec![0u64; SLOTS + 1];
    for (idx, wt) in p.indices.iter().zip(&p.weights) {
        let mut k = 0;
        for s in 0..SLOTS {
            if wt[s] > 0 && idx[s] != FALLBACK_INDEX {
                k += 1;
                if let Some(c) = coverage.get_mut(idx[s] as usize) {
                    *c += 1;
                }
            }
        }
        per[k] += 1;
    }
    p.stats.coverage = coverage;
    p.stats.layers_per_texel = per;
}

fn fmt_num(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ------------------------------------------------------------------ Vorlagen (Basegame, Dateien)

/// Bodentextur-Vorlage zum Hinzufügen (Basegame-Katalog oder aus Dateien).
#[derive(Clone, Debug, PartialEq)]
pub struct GroundTemplate {
    /// Herkunft, z. B. `mapUS` oder `Dateien`.
    pub source: String,
    pub name: String,
    pub noise_frequency: f32,
    pub layers: Vec<NewLayer>,
}

impl GroundTemplate {
    pub fn to_new(&self) -> NewGroundTexture {
        NewGroundTexture { name: self.name.clone(), combined: self.layers.len() > 1, noise_frequency: self.noise_frequency, layers: self.layers.clone() }
    }

    /// Diffuse der ersten Variante (Vorschaubild, „schon in der Map“).
    pub fn diffuse(&self) -> Option<&str> {
        self.layers.first().and_then(|l| l.diffuse.as_deref())
    }
}

/// Datei mit `.png`-Namen auf der Platte (GIANTS: `.png` im i3d → gleichnamige `.dds`).
fn texture_exists(p: &std::path::Path) -> bool {
    p.is_file() || p.with_extension("dds").is_file() || p.with_extension("png").is_file()
}

/// Basegame-Bodentexturen: die `<Layers>` von `maps/*/map*.i3d` (mit allen Einstellungen) und übrige
/// `*_diffuse` aus `maps/*/textures/terrain` (Standardwerte). Dateinamen als `$data/…`, Reihenfolge je Map.
pub fn basegame_catalog(data_dir: &std::path::Path) -> Vec<GroundTemplate> {
    let maps_dir = data_dir.join("maps");
    let mut maps: Vec<String> = std::fs::read_dir(&maps_dir)
        .map(|r| r.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    maps.sort();
    // mapUS zuerst (Referenzmap), dann alphabetisch
    maps.sort_by_key(|m| m != "mapUS");
    let mut out = Vec::new();
    for m in maps {
        let i3d = maps_dir.join(&m).join(format!("{m}.i3d"));
        let mut known: Vec<String> = Vec::new();
        if let Ok(bytes) = std::fs::read(&i3d) {
            for t in templates_from_i3d(&bytes, &m) {
                known.extend(t.layers.iter().filter_map(|l| l.diffuse.clone()).map(|d| d.to_ascii_lowercase()));
                out.push(t);
            }
        }
        out.extend(templates_from_folder(data_dir, &format!("maps/{m}/textures/terrain"), &m, &known));
    }
    out
}

/// Ausschnitt `<Files>` und `<Layers>` einer i3d (ohne den ganzen Szenengraphen zu parsen).
fn templates_from_i3d(bytes: &[u8], source: &str) -> Vec<GroundTemplate> {
    let find = |needle: &[u8], from: usize| bytes[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from);
    let section = |open: &[u8], close: &[u8]| -> Option<&[u8]> {
        let a = find(open, 0)?;
        let b = find(close, a)? + close.len();
        Some(&bytes[a..b])
    };
    let (Some(files), Some(layers)) = (section(b"<Files>", b"</Files>"), section(b"<Layers>", b"</Layers>")) else { return Vec::new() };
    let mut xml = br#"<?xml version="1.0" encoding="iso-8859-1"?><i3D name="c" version="1.6">"#.to_vec();
    xml.extend_from_slice(files);
    xml.extend_from_slice(br#"<Scene><TerrainTransformGroup name="t" nodeId="1">"#);
    xml.extend_from_slice(layers);
    xml.extend_from_slice(b"</TerrainTransformGroup></Scene></i3D>");
    let Ok(doc) = i3dxml::Document::from_bytes(&xml) else { return Vec::new() };
    let map = MapDocument::from_document(doc, None, crate::PathConfig::default());
    templates_from_map(&map, source)
}

/// Alle Bodentexturen einer Map als Vorlagen (Dateinamen wie in deren `<File>`).
pub fn templates_from_map(map: &MapDocument, source: &str) -> Vec<GroundTemplate> {
    let Some(layers) = map.terrain_layers() else { return Vec::new() };
    let doc = map.document();
    let file = |node: NodeId, attr: &str| -> Option<String> {
        let id: u32 = doc.get(node, attr)?.trim().parse().ok()?;
        map.file(id).map(|f| f.filename.clone())
    };
    layers
        .ground_textures()
        .into_iter()
        .filter(|g| !g.layers.is_empty())
        .map(|g| GroundTemplate {
            source: source.to_string(),
            noise_frequency: g.combined.map_or(2.0, |c| layers.combined[c].noise_frequency),
            layers: g
                .layers
                .iter()
                .map(|&i| {
                    let l = &layers.layers[i];
                    let node = l.node.expect("aus dem Dokument");
                    NewLayer {
                        name: l.name.clone(),
                        diffuse: file(node, "detailMapId"),
                        normal: file(node, "normalMapId"),
                        height: file(node, "heightMapId"),
                        displacement: file(node, "displacementMapId"),
                        attrs: map
                            .attrs(node)
                            .into_iter()
                            .filter(|(a, _)| a != "name" && a != "weightMapId" && !LAYER_FILE_ATTRS.iter().any(|f| f.0 == a))
                            .collect(),
                    }
                })
                .collect(),
            name: g.name,
        })
        .collect()
}

/// `*_diffuse` eines Ordners (relativ zu `data_dir`), die nicht in `known` stehen, gruppiert nach Name ohne
/// Variantennummer (`dirt01`, `dirt02` → `dirt`).
fn templates_from_folder(data_dir: &std::path::Path, rel: &str, source: &str, known: &[String]) -> Vec<GroundTemplate> {
    let Ok(rd) = std::fs::read_dir(data_dir.join(rel)) else { return Vec::new() };
    let mut stems: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let (stem, ext) = n.rsplit_once('.')?;
            (ext.eq_ignore_ascii_case("dds") || ext.eq_ignore_ascii_case("png")).then(|| stem.strip_suffix("_diffuse").map(str::to_string))?
        })
        .collect();
    stems.sort();
    stems.dedup();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for s in stems {
        let filename = format!("$data/{rel}/{s}_diffuse.png");
        if known.contains(&filename.to_ascii_lowercase()) {
            continue;
        }
        let base = s.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        match groups.iter_mut().find(|g| g.0 == base) {
            Some(g) if g.1.len() < MAX_VARIANTS => g.1.push(s),
            Some(_) => {}
            None => groups.push((base, vec![s])),
        }
    }
    groups
        .into_iter()
        .map(|(base, variants)| GroundTemplate {
            source: source.to_string(),
            name: base.to_ascii_uppercase(),
            noise_frequency: 2.0,
            layers: variants.iter().map(|v| layer_from_stem(data_dir, rel, "$data/", v)).collect(),
        })
        .collect()
}

/// Layer zu `<dir>/<stem>_diffuse`: Normal/Height/Displacement, falls vorhanden.
fn layer_from_stem(disk_root: &std::path::Path, rel: &str, prefix: &str, stem: &str) -> NewLayer {
    let file = |suffix: &str| {
        let r = format!("{rel}/{stem}_{suffix}.png");
        texture_exists(&disk_root.join(&r)).then(|| format!("{prefix}{r}"))
    };
    NewLayer {
        name: stem.to_string(),
        diffuse: Some(format!("{prefix}{rel}/{stem}_diffuse.png")),
        normal: file("normal"),
        height: file("height"),
        displacement: file("displacement"),
        attrs: Vec::new(),
    }
}

/// Vorlage aus einer Diffuse-Datei auf der Platte: Normal/Height/Displacement daneben (`x_diffuse` → `x_normal` …)
/// und weitere Varianten (`dirt01_diffuse` → `dirt02…04`). Dateinamen wie sie die i3d schreiben würde
/// (`to_i3d` ist z. B. [`crate::PathConfig::to_i3d_filename`]).
pub fn template_from_diffuse(path: &std::path::Path, to_i3d: &dyn Fn(&std::path::Path) -> String) -> GroundTemplate {
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
    let (base, has_suffix) = match stem.strip_suffix("_diffuse") {
        Some(b) => (b.to_string(), true),
        None => (stem.clone(), false),
    };
    let sibling = |name: &str, suffix: &str| -> Option<String> {
        if !has_suffix {
            return None;
        }
        let p = dir.join(format!("{name}_{suffix}.{ext}"));
        texture_exists(&p).then(|| to_i3d(&p.with_extension(&ext)))
    };
    let mut names = vec![base.clone()];
    let digits = base.len() - base.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if has_suffix && digits > 0 {
        let root = &base[..base.len() - digits];
        let first: usize = base[base.len() - digits..].parse().unwrap_or(1);
        for k in first + 1..first + MAX_VARIANTS {
            let n = format!("{root}{k:0digits$}");
            if !texture_exists(&dir.join(format!("{n}_diffuse.{ext}"))) {
                break;
            }
            names.push(n);
        }
    }
    let layers = names
        .iter()
        .map(|n| NewLayer {
            name: n.clone(),
            diffuse: Some(to_i3d(&if has_suffix { dir.join(format!("{n}_diffuse.{ext}")) } else { path.to_path_buf() })),
            normal: sibling(n, "normal"),
            height: sibling(n, "height"),
            displacement: sibling(n, "displacement"),
            attrs: Vec::new(),
        })
        .collect();
    let group = base.trim_end_matches(|c: char| c.is_ascii_digit());
    GroundTemplate { source: "Dateien".into(), name: if group.is_empty() { base.to_ascii_uppercase() } else { group.to_ascii_uppercase() }, noise_frequency: 2.0, layers }
}
