//! Foliage-Definition des Terrains (`<Layers>` → `<FoliageSystem>`), nur lesend.
//!
//! ```xml
//! <FoliageSystem cellSize="8" graphicsCellScale="2" …>
//!   <FoliageMultiLayer densityMapId="640" numChannels="11" numTypeIndexChannels="6" compressionChannels="6">
//!     <FoliageType name="decoFoliage" foliageXmlId="582"/>   <!-- Typindex 1 -->
//! ```
//! Siehe `docs/format/foliage.md`.

use std::path::PathBuf;

use crate::document::MapDocument;
use crate::NodeId;

/// Ein `<FoliageType>`; Typindex = Position + 1.
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageTypeRef {
    /// Das `<FoliageType>`-Element.
    pub node: Option<NodeId>,
    pub name: String,
    /// Dateiname der Foliage-XML wie in `<File>` (`$data/foliage/…`).
    pub xml_filename: Option<String>,
    /// `foliageXmlId` → Foliage-XML.
    pub xml: Option<PathBuf>,
}

/// Ein `<FoliageMultiLayer>` (eine Density Map).
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageMultiLayer {
    /// Das `<FoliageMultiLayer>`-Element.
    pub node: Option<NodeId>,
    /// `densityMapId` (Schlüssel der Data Plane).
    pub file_id: Option<u32>,
    /// `densityMapId` → Datei (in der i3d `.png`, auf der Platte `.gdm`).
    pub density_map: Option<PathBuf>,
    pub num_channels: u32,
    /// Untere Bits = Typindex (0: Einzeltyp-Layer, Pixel = Zustand).
    pub num_type_index_channels: u32,
    pub types: Vec<FoliageTypeRef>,
}

impl FoliageMultiLayer {
    /// GDM-Pfad (`.png` → `.gdm`) [V für mapUS].
    pub fn gdm_path(&self) -> Option<PathBuf> {
        self.density_map.as_ref().map(|p| p.with_extension("gdm"))
    }

    /// Höchstzahl FoliageTypes: 2^Typ-Kanäle − 1 (Typindex 0 = leer); Einzeltyp-Layer (0 Typ-Kanäle) genau 1.
    pub fn max_types(&self) -> usize {
        max_types(self.num_type_index_channels)
    }

    /// Kanäle für den Zustand (Wachstum, Pflanzenart) hinter dem Typindex.
    pub fn state_channels(&self) -> u32 {
        self.num_channels.saturating_sub(self.num_type_index_channels)
    }
}

/// Höchstzahl FoliageTypes bei `type_index_channels` Typ-Kanälen.
pub fn max_types(type_index_channels: u32) -> usize {
    if type_index_channels == 0 { 1 } else { (1usize << type_index_channels.min(16)) - 1 }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoliageSystem {
    /// `cellSize` (m, Standard 8) und `graphicsCellScale` (Standard 2).
    pub cell_size: f32,
    pub graphics_cell_scale: f32,
    pub multi_layers: Vec<FoliageMultiLayer>,
}

impl MapDocument {
    /// `<FoliageSystem>` des (ersten) Terrains; `None` ohne Terrain bzw. ohne FoliageSystem.
    pub fn foliage_system(&self) -> Option<FoliageSystem> {
        let terrain = self.terrain_node()?;
        let doc = self.document();
        let layers = doc.find(terrain, "Layers")?;
        let fs = doc.find(layers, "FoliageSystem")?;
        let num = |n, k: &str| doc.get(n, k).and_then(|v| v.trim().parse::<f32>().ok());
        let id = |n, k: &str| doc.get(n, k).and_then(|v| v.trim().parse::<u32>().ok());
        let file = |n, k: &str| id(n, k).and_then(|i| self.file(i)).map(|f| f.path.clone());
        let multi_layers = doc
            .children(fs)
            .filter(|&m| doc.tag(m) == "FoliageMultiLayer")
            .map(|m| FoliageMultiLayer {
                node: Some(m),
                file_id: id(m, "densityMapId"),
                density_map: file(m, "densityMapId"),
                num_channels: id(m, "numChannels").unwrap_or(0),
                num_type_index_channels: id(m, "numTypeIndexChannels").unwrap_or(0),
                types: doc
                    .children(m)
                    .filter(|&t| doc.tag(t) == "FoliageType")
                    .map(|t| FoliageTypeRef {
                        node: Some(t),
                        name: doc.get(t, "name").map(|s| s.into_owned()).unwrap_or_default(),
                        xml_filename: id(t, "foliageXmlId").and_then(|i| self.file(i)).map(|f| f.filename.clone()),
                        xml: file(t, "foliageXmlId"),
                    })
                    .collect(),
            })
            .collect();
        Some(FoliageSystem {
            cell_size: num(fs, "cellSize").filter(|v| *v > 0.0).unwrap_or(8.0),
            graphics_cell_scale: num(fs, "graphicsCellScale").filter(|v| *v > 0.0).unwrap_or(2.0),
            multi_layers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PathConfig;
    use std::path::Path;

    #[test]
    fn parses_foliage_system() {
        let xml = r#"<i3D name="t"><Files>
    <File fileId="5" filename="$data/foliage/wheat/wheat.xml"/>
    <File fileId="9" filename="data/densityMap_fruits.png"/>
  </Files><Scene>
    <TerrainTransformGroup name="terrain" nodeId="1"><Layers>
      <FoliageSystem cellSize="8" graphicsCellScale="2">
        <FoliageMultiLayer densityMapId="9" numChannels="11" numTypeIndexChannels="6" compressionChannels="6">
          <FoliageType name="wheat" foliageXmlId="5"/>
          <FoliageType name="lost" foliageXmlId="77"/>
        </FoliageMultiLayer>
      </FoliageSystem>
    </Layers></TerrainTransformGroup></Scene></i3D>"#;
        let d = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
        let map = MapDocument::from_document(d, Some("C:/maps/t/t.i3d".into()), PathConfig::with_data_dir("C:/game/data"));
        let fs = map.foliage_system().unwrap();
        assert_eq!((fs.cell_size, fs.graphics_cell_scale), (8.0, 2.0));
        let m = &fs.multi_layers[0];
        assert_eq!((m.num_channels, m.num_type_index_channels), (11, 6));
        assert!(m.gdm_path().unwrap().ends_with("data/densityMap_fruits.gdm"));
        assert_eq!(m.types[0].xml.as_deref(), Some(Path::new("C:/game/data/foliage/wheat/wheat.xml")));
        assert_eq!(m.types[1].xml, None);
    }

    #[test]
    fn map_us_foliage_system() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let fs = map.foliage_system().unwrap();
        assert_eq!(fs.multi_layers.len(), 4);
        assert_eq!(fs.multi_layers.iter().map(|m| m.types.len()).collect::<Vec<_>>(), [1, 30, 1, 1]);
        assert_eq!(fs.multi_layers[1].types[6].name, "wheat", "Typindex 7");
        assert!(fs.multi_layers.iter().all(|m| m.density_map.is_some() && m.types.iter().all(|t| t.xml.is_some())));
    }
}
