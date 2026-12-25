//! Masken der prozeduralen Platzierung (`<ProceduralPlacementMasks>` im TerrainTransformGroup): 8-Bit-Graustufen-PNGs,
//! 0 = nichts platzieren, 255 = voll. Geladen und bearbeitet werden sie wie die übrigen Data Planes.
//!
//! Die Blockmaske (`blockMaskFileId`) enthält statt einer Stärke Bits: Sie sperrt Texturen, Foliage und Bäume
//! ([V] Werte 0–7 in den Basegame-Maps, Zuordnung der Bits siehe `docs/ge-tests.md`, T28).

use std::sync::Arc;

use terrain::Grid;

use crate::brush::RasterMap;
use crate::foliage_edit::PlaneSnapshot;
use crate::planes::{PlaneDef, PlaneImage, PlaneKind};
use crate::terrain_edit::RasterDelta;
use crate::{history, Command, MapDocument, NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

pub const LOCK_TEXTURE: u32 = 1;
pub const LOCK_FOLIAGE: u32 = 2;
pub const LOCK_TREES: u32 = 4;
/// Voller Wert einer Maske.
pub const MASK_FULL: u32 = 255;

const MASKS: &str = "ProceduralPlacementMasks";
const BLOCK_NAME: &str = "BLOCKMASK";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaskInfo {
    pub name: String,
    pub file_id: u32,
    pub filename: String,
    /// `<Mask>`.
    pub node: NodeId,
}

impl MapDocument {
    fn masks_element(&self) -> Option<NodeId> {
        self.document().find(self.terrain_node()?, MASKS)
    }

    /// Masken der Map in Dateireihenfolge, ohne die Blockmaske.
    pub fn placement_masks(&self) -> Vec<MaskInfo> {
        let doc = self.document();
        let masks = self.masks_element().into_iter().flat_map(|el| doc.children(el)).filter(|&m| doc.tag(m) == "Mask");
        masks
            .filter_map(|node| {
                let file_id = doc.get(node, "fileId")?.trim().parse().ok()?;
                Some(MaskInfo { name: doc.get(node, "name")?.into_owned(), file_id, filename: self.file(file_id)?.filename.clone(), node })
            })
            .collect()
    }

    /// `fileId` der Blockmaske.
    pub fn block_mask(&self) -> Option<u32> {
        let id = self.document().get(self.masks_element()?, "blockMaskFileId")?.trim().parse().ok()?;
        self.file(id).map(|_| id)
    }

    /// Masken und Blockmaske als Data Planes.
    pub(crate) fn mask_defs(&self) -> Vec<PlaneDef> {
        let def = |name: String, file_id: u32| PlaneDef {
            kind: PlaneKind::Mask,
            name,
            file_id,
            filename: self.file(file_id).map(|f| f.filename.clone()).unwrap_or_default(),
            num_channels: 8,
            type_index_channels: 0,
            groups: Vec::new(),
            foliage_types: Vec::new(),
        };
        let masks = self.placement_masks().into_iter().map(|m| def(m.name, m.file_id));
        masks.chain(self.block_mask().map(|id| def(BLOCK_NAME.into(), id))).collect()
    }

    /// Auflösung neuer Masken: wie die vorhandenen, sonst 1 Texel je Meter.
    fn mask_size(&self) -> Result<usize> {
        for m in self.mask_defs() {
            if let Some(img) = self.plane(m.file_id) {
                return Ok(img.width());
            }
            if let Ok((w, _)) = terrain::png_io::image_size(self.resolve_path(&m.filename)) {
                return Ok(w as usize);
            }
        }
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain".into()))?;
        Ok((geo.size.round() as usize).clamp(64, 8192).next_power_of_two())
    }

    /// Legt eine leere Maske an (ein Undo-Schritt). Die PNG entsteht beim Speichern. Rückgabe: `fileId`.
    pub fn add_placement_mask(&mut self, name: &str) -> Result<u32> {
        let name = name.trim();
        if name.is_empty() {
            return Err(SceneError::Invalid("Die Maske braucht einen Namen".into()));
        }
        if self.placement_masks().iter().any(|m| m.name.eq_ignore_ascii_case(name)) {
            return Err(SceneError::Invalid(format!("Die Maske „{name}“ gibt es schon")));
        }
        self.new_mask(name, false)
    }

    /// `fileId` der Blockmaske, legt sie bei Bedarf an.
    pub fn ensure_block_mask(&mut self) -> Result<u32> {
        match self.block_mask() {
            Some(id) => Ok(id),
            None => self.new_mask(BLOCK_NAME, true),
        }
    }

    fn new_mask(&mut self, name: &str, block: bool) -> Result<u32> {
        let terrain = self.terrain_node().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain".into()))?;
        let size = self.mask_size()?;
        let el = self.masks_element();
        let mut dir = self.dir_of_first(el, "Mask", "fileId");
        // Eine Basegame-Maske im Ordner darf neue Dateien nicht ins Spielverzeichnis lenken.
        if dir.starts_with("$data") || self.path_config().is_protected(&self.resolve_path(&dir)) || el.is_none() {
            dir = "data/masks/".into();
        }
        let stem: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '_' }).collect();
        let taken = |f: &str| self.files().iter().any(|x| x.filename.eq_ignore_ascii_case(f)) || self.resolve_path(f).exists();
        let names = std::iter::once(format!("{dir}{stem}.png")).chain((2..).map(|i| format!("{dir}{stem}_{i}.png")));
        let filename = names.into_iter().find(|f| !taken(f)).expect("unendlich");
        let label = format!("Maske {name} anlegen");
        self.with_transaction(&label, |m| {
            let file_id = m.ensure_file(&filename)?;
            let mut slots = Vec::new();
            history::parent_slots(m.document(), el.unwrap_or(terrain), &mut slots);
            m.edit_structure(&label, slots, |d| {
                let el = match el {
                    Some(el) => el,
                    None => {
                        let el = d.create_element(MASKS);
                        d.append_child(terrain, el)?;
                        el
                    }
                };
                if block {
                    d.set(el, "blockMaskFileId", &file_id.to_string());
                } else {
                    let mask = d.create_element_with("Mask", &[("name", name), ("fileId", &file_id.to_string())]);
                    d.append_child(el, mask)?;
                }
                Ok(())
            })?;
            let def = m.mask_defs().into_iter().find(|d| d.file_id == file_id).expect("eben angelegt");
            let snap = Arc::new(PlaneSnapshot { def, image: PlaneImage::Gray(Grid::new(size, size)) });
            m.set_plane_snapshot(file_id, Some(&snap));
            m.record_raster_edit(&label, RasterDelta::Plane { file_id, before: None, after: Some(snap) });
            Ok(file_id)
        })
    }

    /// Malt in eine Maske oder die Blockmaske: setzt an jedem getroffenen Texel die Bits `bits` auf `value`.
    /// Rückgabe: geänderte Texel.
    pub fn paint_placement_mask(&mut self, file_id: u32, area: &super::Area<'_>, bits: u32, value: u32) -> Result<usize> {
        self.load_plane(file_id)?;
        let geo = self.terrain_geo().ok_or_else(|| SceneError::Invalid("Die Map hat kein Terrain".into()))?;
        let img = self.plane(file_id).expect("geladen");
        let m = RasterMap::texels(geo, img.width(), img.height());
        let Some(rect) = super::place::rect_of(&m, area.min, area.max) else { return Ok(0) };
        self.edit_plane(file_id, "Maske malen", rect, |img, [x0, y0, w, h]| {
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    let p = m.pos(x, y);
                    if super::place::at(p, 0x6d61) < (area.weight)(p) {
                        img.set(x, y, (img.get(x, y) & !bits) | (value & bits));
                    }
                }
            }
        })
    }

    /// Nimmt eine Maske aus der Map. Ihre PNG bleibt liegen; Regeln, die sie nutzen, werden mit entfernt.
    pub fn remove_placement_mask(&mut self, name: &str) -> Result<()> {
        let mask = self.placement_masks().into_iter().find(|m| m.name == name).ok_or_else(|| SceneError::Invalid(format!("keine Maske „{name}“")))?;
        self.with_transaction(&format!("Maske {name} löschen"), |m| {
            while let Some(i) = m.placement_rules().iter().position(|r| r.mask == name) {
                m.remove_placement_rule(i)?;
            }
            m.execute(Command::DeleteNode { node: mask.node })?;
            Ok(())
        })
    }
}
