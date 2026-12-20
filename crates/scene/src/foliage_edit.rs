//! Foliage-Layer verwalten (Fenster „Foliage Layers“, Python `ge.*Foliage*`): FoliageTypes hinzufügen und löschen,
//! neue `<FoliageMultiLayer>` mit eigener Density Map anlegen, Typ-/Zustandskanäle umbauen.
//!
//! Pixel einer Foliage-GDM = `typIndex | (zustand << numTypeIndexChannels)` [V, siehe `docs/format/foliage.md`].
//! - Typindex 0 = leer, k = k-ter `<FoliageType>` → höchstens `2^Typ-Kanäle − 1` Typen (mapUS-Früchte: 6 Kanäle → 63).
//!   Einzeltyp-Layer (`numTypeIndexChannels="0"`): Pixel = Zustand, genau ein Typ.
//! - Zustand = restliche Kanäle; ein Typ braucht so viele, wie seine Foliage-XML belegt (max. `densityMapChannelOffset
//!   + numDensityMapChannels` ihrer `<foliageLayer>`: meist 4, Früchte mit Kraut 5, Steine 3).
//! - Hinzufügen hängt den Typ hinten an (Typindex = Anzahl + 1): die GDM bleibt unverändert. Löschen eines Typs in der
//!   Mitte verschiebt alle späteren Indizes: die GDM wird umgeschrieben. Mehr Typ-Kanäle („Limit erhöhen“) schreiben
//!   die GDM ebenfalls um (`compressionChannels` = Typ-Kanäle wie im Basegame).
//!
//! Jede Operation ist ein Undo-Schritt (XML + vollständiger Plane-Zustand, `RasterDelta::Plane`).

use std::path::PathBuf;
use std::sync::Arc;

use terrain::{Gdm, GdmHeader};

use crate::document::MapDocument;
use crate::foliage_layers::{max_types, FoliageMultiLayer, FoliageSystem};
use crate::planes::{LoadedPlane, PlaneDef, PlaneImage};
use crate::terrain_edit::RasterDelta;
use crate::{Command, NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Höchstzahl Kanäle einer Foliage-Density-Map (Editor und GE lesen sie als 16-bit-Werte [H GE]).
pub const MAX_FOLIAGE_CHANNELS: u32 = 16;

/// Kantenlängen neuer Density Maps.
pub const DENSITY_SIZES: [usize; 4] = [1024, 2048, 4096, 8192];

/// Vollständiger Zustand einer geladenen Plane (Undo von Strukturänderungen).
#[derive(Clone)]
pub(crate) struct PlaneSnapshot {
    pub def: PlaneDef,
    pub image: PlaneImage,
}

impl std::fmt::Debug for PlaneSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PlaneSnapshot({} {}²)", self.def.filename, self.image.width())
    }
}

/// Wohin ein neuer FoliageType kommt.
#[derive(Clone, Debug, PartialEq)]
pub enum FoliageTarget {
    /// In den vorhandenen MultiLayer mit diesem Index (Reihenfolge im FoliageSystem).
    Layer(usize),
    /// Neuer `<FoliageMultiLayer>` mit eigener, leerer Density Map (`size`², `type_index_channels` = 0: Einzeltyp).
    New { size: usize, type_index_channels: u32 },
}

/// Grund, warum ein Typ nicht in einen Layer passt.
#[derive(Clone, Debug, PartialEq)]
pub enum FoliageFit {
    Fits,
    /// Alle Typindizes belegt: Typ-Kanäle erhöhen.
    TypeLimit { used: usize, max: usize, type_channels: u32 },
    /// Zu wenige Zustandskanäle für die Foliage-XML.
    StateChannels { needed: u32, available: u32 },
}

impl FoliageFit {
    pub fn message(&self) -> String {
        match self {
            FoliageFit::Fits => "passt".into(),
            FoliageFit::TypeLimit { used, max, type_channels: 0 } => {
                format!("Einzeltyp-Layer: {used} von {max} Typ belegt. Für mehr Typen Typ-Kanäle hinzufügen oder eine neue Density Map anlegen.")
            }
            FoliageFit::TypeLimit { used, max, .. } => {
                format!("Maximale Anzahl Foliage-Typen erreicht ({used} von {max}). Erst das Limit erhöhen (ein Typ-Kanal mehr verdoppelt es).")
            }
            FoliageFit::StateChannels { needed, available } => {
                format!("Die Foliage-XML braucht {needed} Zustandskanäle, der Layer hat nur {available}.")
            }
        }
    }
}

impl FoliageMultiLayer {
    /// Passt ein weiterer Typ mit `state_channels` Zustandskanälen hinein?
    pub fn fit(&self, state_channels: u32) -> FoliageFit {
        if self.types.len() >= self.max_types() {
            return FoliageFit::TypeLimit { used: self.types.len(), max: self.max_types(), type_channels: self.num_type_index_channels };
        }
        if state_channels > self.state_channels() {
            return FoliageFit::StateChannels { needed: state_channels, available: self.state_channels() };
        }
        FoliageFit::Fits
    }
}

/// Neuer Pixelwert beim Umbau `(alte Typ-Kanäle, alte Zustandskanäle)` → `(neue …)`; `remap` ordnet Typindizes neu
/// zu (`None` = Pixel leeren). Einzeltyp-Layer: Zustand ≠ 0 ⇒ Typ 1.
fn convert(v: u32, old: (u32, u32), new: (u32, u32), remap: &dyn Fn(u32) -> Option<u32>) -> u32 {
    let mask = |n: u32| if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
    let (t, s) = if old.0 == 0 { (u32::from(v != 0), v & mask(old.1)) } else { (v & mask(old.0), (v >> old.0) & mask(old.1)) };
    if t == 0 {
        return 0;
    }
    let Some(t) = remap(t) else { return 0 };
    let s = s & mask(new.1);
    if new.0 == 0 {
        if t == 1 { s } else { 0 }
    } else {
        t | (s << new.0)
    }
}

fn gdm_header(size: usize, type_channels: u32, state_channels: u32) -> Result<GdmHeader> {
    let bounds = if type_channels > 0 && state_channels > 0 { vec![type_channels as u8] } else { Vec::new() };
    GdmHeader::new_fs25(size, (type_channels + state_channels) as u8, bounds, type_channels as u8).map_err(|e| SceneError::Invalid(e.to_string()))
}

impl MapDocument {
    fn foliage_system_element(&self) -> Option<NodeId> {
        let t = self.terrain_node()?;
        let layers = self.document().find(t, "Layers")?;
        self.document().find(layers, "FoliageSystem")
    }

    /// Pfade der Foliage-Density-Maps (`.gdm`).
    fn foliage_gdm_paths(&self) -> Vec<PathBuf> {
        self.foliage_system().map(|fs| fs.multi_layers.iter().filter_map(|m| m.gdm_path()).collect()).unwrap_or_default()
    }

    /// Vor dem ersten Umbau merken, welche Density Maps auf der Platte zur Map gehören.
    fn remember_foliage_files(&mut self) {
        if self.planes.saved_foliage_files.is_none() {
            self.planes.saved_foliage_files = Some(self.foliage_gdm_paths());
        }
    }

    /// Defs geladener Planes nach XML-Änderungen auffrischen (Typnamen, Kanäle).
    pub(crate) fn refresh_plane_defs(&mut self) {
        let defs = self.plane_defs();
        for (id, p) in self.planes.loaded.iter_mut() {
            if let Some(d) = defs.iter().find(|d| d.file_id == *id) {
                p.def = d.clone();
            }
        }
    }

    fn plane_snapshot(&self, file_id: u32) -> Option<Arc<PlaneSnapshot>> {
        self.planes.loaded.get(&file_id).map(|p| Arc::new(PlaneSnapshot { def: p.def.clone(), image: p.image.clone() }))
    }

    /// Plane-Zustand setzen (`None` = entladen); Undo/Redo von Strukturänderungen.
    pub(crate) fn set_plane_snapshot(&mut self, file_id: u32, snap: Option<&PlaneSnapshot>) {
        match snap {
            Some(s) => {
                let (w, h) = (s.image.width(), s.image.height());
                self.planes.loaded.insert(file_id, LoadedPlane { def: s.def.clone(), image: s.image.clone(), cache: None, dirty: true });
                self.changes.planes_changed.push((file_id, [0, 0, w, h]));
            }
            None => {
                self.planes.loaded.remove(&file_id);
            }
        }
        self.changes.foliage_changed = true;
        self.revision += 1;
    }

    /// Gelöschte Foliage-Density-Maps beim Speichern an derselben Stelle entfernen (nie geschützte Pfade).
    pub(crate) fn delete_removed_foliage_files(&mut self) -> Vec<PathBuf> {
        let current = self.foliage_gdm_paths();
        let mut deleted = Vec::new();
        for p in self.planes.saved_foliage_files.iter().flatten() {
            if current.contains(p) || self.path_config().is_protected(p) || !p.is_file() {
                continue;
            }
            if std::fs::remove_file(p).is_ok() {
                deleted.push(p.clone());
            }
        }
        deleted
    }

    pub(crate) fn mark_foliage_files_saved(&mut self) {
        if self.planes.saved_foliage_files.is_some() {
            self.planes.saved_foliage_files = Some(self.foliage_gdm_paths());
        }
    }

    fn multi_layer(&self, index: usize) -> Result<(FoliageSystem, FoliageMultiLayer)> {
        let fs = self.foliage_system().ok_or_else(|| SceneError::Invalid("Die Map hat kein FoliageSystem.".into()))?;
        let ml = fs.multi_layers.get(index).cloned().ok_or_else(|| SceneError::Invalid(format!("Kein FoliageMultiLayer {index}")))?;
        Ok((fs, ml))
    }

    /// Pixel je Typ eines MultiLayers (Index 0 = Typ 1). Lädt die Density Map bei Bedarf.
    pub fn foliage_usage(&mut self, layer: usize) -> Result<Vec<u64>> {
        let (_, ml) = self.multi_layer(layer)?;
        let id = ml.file_id.ok_or_else(|| SceneError::Invalid("MultiLayer ohne densityMapId".into()))?;
        self.load_plane(id)?;
        let img = self.plane(id).expect("geladen");
        let mut out = vec![0u64; ml.types.len().max(1)];
        let tic = ml.num_type_index_channels;
        let mask = if tic == 0 { 0 } else { (1u32 << tic) - 1 };
        let mut count = |v: u32| {
            let t = if tic == 0 { u32::from(v != 0) } else { v & mask };
            if t > 0 {
                if let Some(c) = out.get_mut(t as usize - 1) {
                    *c += 1;
                }
            }
        };
        match img {
            PlaneImage::Gdm(g) => match &g.image {
                terrain::GdmImage::U8(g) => g.data.iter().for_each(|&v| count(v as u32)),
                terrain::GdmImage::U16(g) => g.data.iter().for_each(|&v| count(v as u32)),
                terrain::GdmImage::U32(g) => g.data.iter().for_each(|&v| count(v)),
            },
            PlaneImage::Grle(_) => {}
        }
        out.truncate(ml.types.len());
        Ok(out)
    }

    /// Ordner neuer Density Maps: wie die erste vorhandene Foliage-Density-Map, sonst `data/`.
    fn density_dir(&self) -> String {
        let doc = self.document();
        let first = self.foliage_system_element().and_then(|fs| {
            doc.children(fs)
                .filter(|&m| doc.tag(m) == "FoliageMultiLayer")
                .find_map(|m| doc.get(m, "densityMapId")?.trim().parse::<u32>().ok().and_then(|id| self.file(id)).map(|f| f.filename.clone()))
        });
        match first.as_deref().and_then(|f| f.rfind('/')) {
            Some(i) => first.unwrap()[..=i].to_string(),
            None => "data/".into(),
        }
    }

    fn unique_density_filename(&self, dir: &str, name: &str) -> String {
        let base: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        let taken = |f: &str| {
            let gdm = std::path::Path::new(f).with_extension("gdm").to_string_lossy().replace('\\', "/");
            self.files().iter().any(|x| x.filename.eq_ignore_ascii_case(f)) || self.resolve_path(&gdm).exists()
        };
        let first = format!("{dir}densityMap_{base}.png");
        if !taken(&first) {
            return first;
        }
        (2..).map(|i| format!("{dir}densityMap_{base}{i}.png")).find(|f| !taken(f)).expect("unendlich")
    }

    /// Fügt einen FoliageType hinzu (ein Undo-Schritt). `state_channels` = Zustandskanäle, die die Foliage-XML braucht.
    /// Rückgabe: (MultiLayer-Index, Typindex 1-basiert).
    pub fn add_foliage_type(&mut self, target: &FoliageTarget, name: &str, xml_filename: &str, state_channels: u32) -> Result<(usize, u32)> {
        let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        if name.is_empty() || xml_filename.is_empty() {
            return Err(SceneError::Invalid("Name und Foliage-XML angeben".into()));
        }
        let fs = self.foliage_system().unwrap_or_default();
        if fs.multi_layers.iter().flat_map(|m| &m.types).any(|t| t.name.eq_ignore_ascii_case(&name)) {
            return Err(SceneError::Invalid(format!("Es gibt schon einen FoliageType {name}.")));
        }
        match target {
            FoliageTarget::Layer(i) => {
                let ml = fs.multi_layers.get(*i).ok_or_else(|| SceneError::Invalid(format!("Kein FoliageMultiLayer {i}")))?;
                let fit = ml.fit(state_channels);
                if fit != FoliageFit::Fits {
                    return Err(SceneError::Invalid(fit.message()));
                }
                let node = ml.node.expect("aus dem Dokument");
                let label = format!("Foliage {name} hinzufügen");
                self.begin_transaction(&label);
                let r = (|| -> Result<()> {
                    let out = self.execute(Command::CreateNode { parent: Some(node), index: None, tag: "FoliageType".into(), attrs: vec![("name".into(), name.clone())] })?;
                    let t = out.created.ok_or_else(|| SceneError::Invalid("FoliageType nicht angelegt".into()))?;
                    self.execute(Command::SetFileRef { node: t, attr: "foliageXmlId".into(), filename: Some(xml_filename.into()) })?;
                    Ok(())
                })();
                if let Err(e) = r {
                    self.cancel_transaction();
                    return Err(e);
                }
                self.changes.foliage_changed = true;
                self.commit_transaction();
                Ok((*i, ml.types.len() as u32 + 1))
            }
            FoliageTarget::New { size, type_index_channels } => {
                let tic = *type_index_channels;
                if tic + state_channels > MAX_FOLIAGE_CHANNELS || state_channels == 0 {
                    return Err(SceneError::Invalid(format!("Höchstens {MAX_FOLIAGE_CHANNELS} Kanäle (Typ + Zustand).")));
                }
                let header = gdm_header(*size, tic, state_channels)?;
                self.remember_foliage_files();
                let terrain = self.terrain_node().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain.".into()))?;
                let layers = self.document().find(terrain, "Layers").ok_or_else(|| SceneError::Invalid("Das Terrain hat keine <Layers>.".into()))?;
                let filename = self.unique_density_filename(&self.density_dir(), &name);
                let label = format!("Foliage-Layer {name} anlegen");
                self.begin_transaction(&label);
                let r = (|| -> Result<NodeId> {
                    let fs_el = match self.foliage_system_element() {
                        Some(f) => f,
                        None => self
                            .execute(Command::CreateNode {
                                parent: Some(layers),
                                index: None,
                                tag: "FoliageSystem".into(),
                                attrs: vec![("cellSize".into(), "8".into()), ("graphicsCellScale".into(), "2".into())],
                            })?
                            .created
                            .ok_or_else(|| SceneError::Invalid("FoliageSystem nicht angelegt".into()))?,
                    };
                    let mut attrs = vec![("numChannels".to_string(), (tic + state_channels).to_string()), ("numTypeIndexChannels".to_string(), tic.to_string())];
                    if tic > 0 {
                        attrs.push(("compressionChannels".into(), tic.to_string()));
                    }
                    let ml = self.execute(Command::CreateNode { parent: Some(fs_el), index: None, tag: "FoliageMultiLayer".into(), attrs })?.created.expect("angelegt");
                    self.execute(Command::SetFileRef { node: ml, attr: "densityMapId".into(), filename: Some(filename.clone()) })?;
                    let t = self.execute(Command::CreateNode { parent: Some(ml), index: None, tag: "FoliageType".into(), attrs: vec![("name".into(), name.clone())] })?.created.expect("angelegt");
                    self.execute(Command::SetFileRef { node: t, attr: "foliageXmlId".into(), filename: Some(xml_filename.into()) })?;
                    Ok(ml)
                })();
                let ml = match r {
                    Ok(ml) => ml,
                    Err(e) => {
                        self.cancel_transaction();
                        return Err(e);
                    }
                };
                let file_id: u32 = self.attr(ml, "densityMapId").and_then(|v| v.trim().parse().ok()).expect("gesetzt");
                let def = self.plane_defs().into_iter().find(|d| d.file_id == file_id).expect("Plane-Def");
                let snap = Arc::new(PlaneSnapshot { def, image: PlaneImage::Gdm(Gdm::new(header)) });
                self.set_plane_snapshot(file_id, Some(&snap));
                self.record_raster_edit(&label, RasterDelta::Plane { file_id, before: None, after: Some(snap) });
                self.commit_transaction();
                let index = self.foliage_system().map_or(0, |f| f.multi_layers.len() - 1);
                Ok((index, 1))
            }
        }
    }

    /// Baut einen MultiLayer auf `type_channels` Typ- und `state_channels` Zustandskanäle um (GDM wird umgeschrieben,
    /// Typen und Zustände bleiben erhalten). Typischer Fall: „Limit erhöhen“ = ein Typ-Kanal mehr.
    pub fn set_foliage_channels(&mut self, layer: usize, type_channels: u32, state_channels: u32) -> Result<()> {
        let (_, ml) = self.multi_layer(layer)?;
        if type_channels + state_channels > MAX_FOLIAGE_CHANNELS {
            return Err(SceneError::Invalid(format!("Höchstens {MAX_FOLIAGE_CHANNELS} Kanäle (Typ + Zustand) möglich.")));
        }
        if ml.types.len() > max_types(type_channels) {
            return Err(SceneError::Invalid(format!("{} Typen passen nicht in {type_channels} Typ-Kanäle (max. {}).", ml.types.len(), max_types(type_channels))));
        }
        if state_channels == 0 {
            return Err(SceneError::Invalid("Mindestens ein Zustandskanal".into()));
        }
        let old = (ml.num_type_index_channels, ml.state_channels());
        if old == (type_channels, state_channels) {
            return Ok(());
        }
        let label = format!("Foliage-Kanäle {} → {}", ml.num_channels, type_channels + state_channels);
        self.rewrite_foliage_layer(layer, &label, (type_channels, state_channels), &|t| Some(t), Vec::new())
    }

    /// Löscht einen FoliageType (Typindex 1-basiert). Seine Pixel werden geleert, spätere Typen rücken nach. Der
    /// letzte Typ eines MultiLayers löscht den ganzen Layer samt Density Map (Datei beim Speichern).
    pub fn remove_foliage_type(&mut self, layer: usize, type_index: u32) -> Result<()> {
        let (_, ml) = self.multi_layer(layer)?;
        let ty = ml.types.get(type_index as usize - 1).ok_or_else(|| SceneError::Invalid(format!("Kein Typ {type_index}")))?.clone();
        let doc = self.document();
        let xml_file = ty.node.and_then(|n| doc.get(n, "foliageXmlId")).and_then(|v| v.trim().parse::<u32>().ok());
        let fs_types: Vec<NodeId> = self.foliage_system().map(|f| f.multi_layers.iter().flat_map(|m| m.types.iter().filter_map(|t| t.node)).collect()).unwrap_or_default();
        let shared = |id: Option<u32>, me: NodeId| fs_types.iter().any(|&o| o != me && doc.get(o, "foliageXmlId").and_then(|v| v.trim().parse::<u32>().ok()) == id);
        let mut deletes = Vec::new();
        if let (Some(id), Some(n)) = (xml_file, ty.node) {
            if !shared(Some(id), n) {
                deletes.extend(self.file_element(id));
            }
        }
        if ml.types.len() == 1 {
            // ganzer Layer
            let label = format!("Foliage-Layer {} löschen", ty.name);
            self.remember_foliage_files();
            let file_id = ml.file_id;
            if let Some(id) = file_id {
                let used_elsewhere = self.document().children(self.foliage_system_element().expect("vorhanden")).any(|m| {
                    Some(m) != ml.node && self.document().get(m, "densityMapId").and_then(|v| v.trim().parse::<u32>().ok()) == Some(id)
                });
                if !used_elsewhere {
                    deletes.extend(self.file_element(id));
                }
            }
            let before = file_id.and_then(|id| self.plane_snapshot(id));
            self.begin_transaction(&label);
            let mut cmds = vec![Command::DeleteNode { node: ml.node.expect("aus dem Dokument") }];
            cmds.extend(deletes.into_iter().map(|node| Command::DeleteNode { node }));
            for c in cmds {
                if let Err(e) = self.execute(c) {
                    self.cancel_transaction();
                    return Err(e);
                }
            }
            if let Some(id) = file_id {
                self.set_plane_snapshot(id, None);
                self.record_raster_edit(&label, RasterDelta::Plane { file_id: id, before, after: None });
            }
            self.changes.foliage_changed = true;
            self.commit_transaction();
            return Ok(());
        }
        let label = format!("Foliage {} löschen", ty.name);
        let mut cmds = vec![Command::DeleteNode { node: ty.node.expect("aus dem Dokument") }];
        cmds.extend(deletes.into_iter().map(|node| Command::DeleteNode { node }));
        let k = type_index;
        let keep = (ml.num_type_index_channels, ml.state_channels());
        self.rewrite_foliage_layer(layer, &label, keep, &move |t| match t.cmp(&k) {
            std::cmp::Ordering::Less => Some(t),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(t - 1),
        }, cmds)
    }

    /// GDM eines MultiLayers umschreiben (`remap` je Typindex) und XML anpassen, als ein Undo-Schritt.
    fn rewrite_foliage_layer(&mut self, layer: usize, label: &str, new: (u32, u32), remap: &dyn Fn(u32) -> Option<u32>, mut cmds: Vec<Command>) -> Result<()> {
        let (_, ml) = self.multi_layer(layer)?;
        let file_id = ml.file_id.ok_or_else(|| SceneError::Invalid("MultiLayer ohne densityMapId".into()))?;
        self.load_plane(file_id)?;
        self.remember_foliage_files();
        let before = self.plane_snapshot(file_id).expect("geladen");
        let old = (ml.num_type_index_channels, ml.state_channels());
        let PlaneImage::Gdm(src) = &before.image else { return Err(SceneError::Invalid("keine GDM".into())) };
        let mut header = gdm_header(src.size(), new.0, new.1)?;
        if let (terrain::GdmFormat::Fs25 { reserved, .. }, terrain::GdmFormat::Fs25 { reserved: r, .. }) = (&src.header.format, &mut header.format) {
            *r = *reserved;
        }
        let mut dst = Gdm::new(header);
        let n = src.size();
        for y in 0..n {
            for x in 0..n {
                let v = src.get(x, y);
                if v != 0 {
                    dst.set(x, y, convert(v, old, new, remap));
                }
            }
        }
        let node = ml.node.expect("aus dem Dokument");
        let set = |name: &str, v: Option<String>| Command::SetAttribute { node, name: name.into(), value: v };
        if new != old {
            cmds.push(set("numChannels", Some((new.0 + new.1).to_string())));
            cmds.push(set("numTypeIndexChannels", Some(new.0.to_string())));
            cmds.push(set("compressionChannels", (new.0 > 0).then(|| new.0.to_string())));
        }
        self.begin_transaction(label);
        for c in cmds {
            // compressionChannels entfernen, das es nicht gibt, ist kein Fehler
            let ignore = matches!(&c, Command::SetAttribute { value: None, .. });
            if let Err(e) = self.execute(c) {
                if ignore {
                    continue;
                }
                self.cancel_transaction();
                return Err(e);
            }
        }
        let def = self.plane_defs().into_iter().find(|d| d.file_id == file_id).unwrap_or_else(|| before.def.clone());
        let after = Arc::new(PlaneSnapshot { def, image: PlaneImage::Gdm(dst) });
        self.set_plane_snapshot(file_id, Some(&after));
        self.record_raster_edit(label, RasterDelta::Plane { file_id, before: Some(before), after: Some(after) });
        self.commit_transaction();
        Ok(())
    }

    /// `<File fileId=id>`-Element.
    pub(crate) fn file_element(&self, id: u32) -> Option<NodeId> {
        let doc = self.document();
        let files = doc.find(doc.root(), "Files")?;
        doc.children(files).find(|&f| doc.tag(f) == "File" && doc.get(f, "fileId").and_then(|v| v.trim().parse::<u32>().ok()) == Some(id))
    }
}

/// Eine Basegame-Foliage (`$data/foliage/**.xml` mit `<foliageType>`).
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageTemplate {
    /// Vorschlag für den Typnamen (Dateiname ohne Endung).
    pub name: String,
    /// Dateiname für `<File>` (`$data/foliage/…`).
    pub filename: String,
    pub path: PathBuf,
    /// Benötigte Zustandskanäle (max. Offset + Kanäle der `<foliageLayer>`).
    pub state_channels: u32,
    /// Namen der `<foliageState>` des Hauptlayers.
    pub states: Vec<String>,
}

/// Liest eine Foliage-XML (nur das Nötige): `None`, wenn es keine `<foliageType>`-Datei ist.
pub fn read_foliage_template(path: &std::path::Path, filename: String) -> Option<FoliageTemplate> {
    let text = std::fs::read_to_string(path).ok()?;
    if !text.contains("<foliageType") {
        return None;
    }
    let attr = |tag: &str, name: &str| -> Option<String> {
        let i = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[i..].split('"').next()?.to_string())
    };
    let mut state_channels = 0;
    let mut states = Vec::new();
    let mut first_layer = true;
    let mut in_first = false;
    for part in text.split('<').skip(1) {
        let tag = part.split('>').next().unwrap_or("");
        if tag.starts_with("foliageLayer") {
            let off: u32 = attr(tag, "densityMapChannelOffset").and_then(|v| v.parse().ok()).unwrap_or(0);
            let num: u32 = attr(tag, "numDensityMapChannels").and_then(|v| v.parse().ok()).unwrap_or(0);
            state_channels = state_channels.max(off + num);
            in_first = first_layer;
            first_layer = false;
        } else if tag.starts_with("/foliageLayer") {
            in_first = false;
        } else if tag.starts_with("foliageState ") && in_first {
            states.push(attr(tag, "name").unwrap_or_default());
        }
    }
    let name = path.file_stem()?.to_string_lossy().into_owned();
    Some(FoliageTemplate { name, filename, path: path.to_path_buf(), state_channels: state_channels.max(1), states })
}

/// Alle Basegame-Foliage-XMLs unter `data_dir/foliage`, sortiert nach Pfad.
pub fn basegame_foliage(data_dir: &std::path::Path) -> Vec<FoliageTemplate> {
    let root = data_dir.join("foliage");
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) {
                let rel = p.strip_prefix(data_dir).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                if let Some(t) = read_foliage_template(&p, format!("$data/{rel}")) {
                    out.push(t);
                }
            }
        }
    }
    out.sort_by(|a, b| a.filename.cmp(&b.filename));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_pixels() {
        let id = |t| Some(t);
        // 6+5 → 7+5: Typ und Zustand bleiben
        let v = 7 | (8 << 6);
        assert_eq!(convert(v, (6, 5), (7, 5), &id), 7 | (8 << 7));
        // Einzeltyp (0+4) → 1+4
        assert_eq!(convert(9, (0, 4), (1, 4), &id), 1 | (9 << 1));
        assert_eq!(convert(0, (0, 4), (1, 4), &id), 0);
        // zurück auf Einzeltyp
        assert_eq!(convert(1 | (9 << 1), (1, 4), (0, 4), &id), 9);
        // Typ 2 löschen, 3 → 2
        let rm = |t: u32| match t {
            2 => None,
            t if t > 2 => Some(t - 1),
            t => Some(t),
        };
        assert_eq!(convert(2 | (3 << 6), (6, 5), (6, 5), &rm), 0);
        assert_eq!(convert(3 | (3 << 6), (6, 5), (6, 5), &rm), 2 | (3 << 6));
        // weniger Zustandskanäle schneiden ab
        assert_eq!(convert(1 | (0b11111 << 6), (6, 5), (6, 4), &id), 1 | (0b1111 << 6));
    }
}
