//! Foliage-XMLs (`$data/foliage/<name>/<name>.xml`, Wurzel `<foliageType>`), nur lesend.
//!
//! ```xml
//! <foliageLayer densityMapChannelOffset="0" numDensityMapChannels="4" numBlocksPerUnit="1.8" shapeSource="wheat.i3d">
//!   <foliageStateDefaults width="1" height="1" widthVariance="0.2" heightVariance="0.2" horizontalPositionVariance="0.5"/>
//!   <foliageLodDefaults lod="0" viewDistance="18" blendOutDistance="2" atlasSize="1" atlasOffset="1 0" texCoords="0 0 1 1"/>
//!   <foliageLodDefaults lod="1" viewDistance="80" blendOutDistance="2" …/>
//!   <foliageState name="invisible"/>                                  <!-- Zustandswert 1 -->
//!   <foliageState name="greenSmall" numBlocksPerUnit="3.2">            <!-- Zustandswert 2 -->
//!     <foliageShape probability="1">                                   <!-- Variante (gewichtet) -->
//!       <foliageLod blockShape="0>0|0"/>                               <!-- LOD 0: Indexpfad in shapeSource -->
//!       <foliageLod blockShape="0>1|0"/>                               <!-- LOD 1 -->
//! ```
//! Siehe `docs/format/foliage.md`. Gameplay-Teile (`fruitType`, `growth`, …) werden nicht ausgewertet.

use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

#[derive(Debug, thiserror::Error)]
pub enum FoliageXmlError {
    #[error("{}", t!("I/O: {}", .0))]
    Io(#[from] std::io::Error),
    #[error("XML: {0}")]
    Xml(String),
    #[error("{}", t!("not a foliage XML (root <{}>)", .0))]
    NotFoliage(String),
}

/// Größe/Streuung je Zustand (`foliageStateDefaults`, im `foliageState` überschreibbar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageSize {
    pub width: f32,
    pub height: f32,
    pub width_variance: f32,
    pub height_variance: f32,
    pub horizontal_position_variance: f32,
}

impl Default for FoliageSize {
    fn default() -> Self {
        Self { width: 1.0, height: 1.0, width_variance: 0.0, height_variance: 0.0, horizontal_position_variance: 0.0 }
    }
}

/// `foliageLodDefaults` bzw. Overrides am `foliageLod`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageLodDefaults {
    pub lod: u32,
    pub view_distance: f32,
    pub blend_out_distance: f32,
}

/// Ein `<foliageLod blockShape=…>`.
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageLod {
    /// Indexpfad in der `shapeSource`-i3d, z. B. `0>1|2` (siehe [`parse_index_path`]).
    pub block_shape: String,
    pub view_distance: Option<f32>,
}

/// Ein `<foliageShape probability>`: eine Variante mit ihren LODs.
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageShape {
    /// Gewicht (fehlt = 1).
    pub probability: f32,
    pub lods: Vec<FoliageLod>,
}

/// Ein `<foliageState>`; Zustandswert in der Density Map = Position + 1 (0 = leer).
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageState {
    pub name: String,
    pub blocks_per_unit: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub width_variance: Option<f32>,
    pub height_variance: Option<f32>,
    pub distance_map: Option<String>,
    /// `isHarvestReady="true"` (Erntezustand, auch wenn der Name anders lautet, z. B. Mais `harvestReady3`).
    pub harvest_ready: bool,
    pub shapes: Vec<FoliageShape>,
}

/// Ein `<foliageLayer>` (Bitfeld der Zustandsbits + Darstellung).
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageLayer {
    pub name: Option<String>,
    /// Bitfeld innerhalb der Zustandsbits (nach dem Typindex).
    pub channel_offset: u32,
    pub num_channels: u32,
    /// Blöcke pro Meter und Achse [H] (fehlt, wenn `plantSeparation` gesetzt ist).
    pub blocks_per_unit: Option<f32>,
    /// `plantSeparation="x z"`: Pflanzabstand in m (Reihenkulturen).
    pub plant_separation: Option<[f32; 2]>,
    pub shape_source: String,
    pub aligns_to_sun: bool,
    pub defaults: FoliageSize,
    pub lod_defaults: Vec<FoliageLodDefaults>,
    pub states: Vec<FoliageState>,
}

/// Wirksame Werte eines Zustands (Defaults + Overrides).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectiveState {
    /// Blockabstand in m (x, z).
    pub spacing: [f32; 2],
    pub size: FoliageSize,
}

impl FoliageLayer {
    /// Zustand zum Wert `v` der Density Map (1-basiert; 0 = leer).
    pub fn state(&self, v: u32) -> Option<&FoliageState> {
        v.checked_sub(1).and_then(|i| self.states.get(i as usize))
    }

    pub fn effective(&self, s: &FoliageState) -> EffectiveState {
        // Vorrang: numBlocksPerUnit am Zustand, plantSeparation der Ebene, numBlocksPerUnit der Ebene.
        let spacing = match (s.blocks_per_unit, self.plant_separation, self.blocks_per_unit) {
            (Some(n), _, _) | (None, None, Some(n)) => [1.0 / n.max(0.01); 2],
            (None, Some(p), _) => [p[0].max(0.01), p[1].max(0.01)],
            (None, None, None) => [1.0, 1.0],
        };
        let d = &self.defaults;
        EffectiveState {
            spacing,
            size: FoliageSize {
                width: s.width.unwrap_or(d.width),
                height: s.height.unwrap_or(d.height),
                width_variance: s.width_variance.unwrap_or(d.width_variance),
                height_variance: s.height_variance.unwrap_or(d.height_variance),
                horizontal_position_variance: d.horizontal_position_variance,
            },
        }
    }

    /// Sichtweite und Ausblendbereich eines LOD (Override am `foliageLod`, sonst `foliageLodDefaults`).
    pub fn lod_distance(&self, lod: &FoliageLod, index: usize) -> (f32, f32) {
        let d = self.lod_defaults.iter().find(|d| d.lod as usize == index);
        let vd = lod.view_distance.or(d.map(|d| d.view_distance)).unwrap_or(if index == 0 { 20.0 } else { 80.0 });
        (vd, d.map_or(2.0, |d| d.blend_out_distance))
    }
}

/// Eine Foliage-XML.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoliageXml {
    pub layers: Vec<FoliageLayer>,
}

impl FoliageXml {
    pub fn load(path: &Path) -> Result<FoliageXml, FoliageXmlError> {
        Self::parse(&crate::shader_xml::decode_text(&std::fs::read(path)?))
    }

    pub fn parse(text: &str) -> Result<FoliageXml, FoliageXmlError> {
        let doc = Document::parse(text).map_err(|e| FoliageXmlError::Xml(e.to_string()))?;
        let root = doc.root();
        if !doc.is_element(root) || doc.tag(root) != "foliageType" {
            return Err(FoliageXmlError::NotFoliage(if doc.is_element(root) { doc.tag(root).to_string() } else { String::new() }));
        }
        let layers = doc.children(root).filter(|&l| doc.tag(l) == "foliageLayer").map(|l| layer(&doc, l)).collect();
        Ok(FoliageXml { layers })
    }
}

fn s(doc: &Document, n: NodeId, k: &str) -> Option<String> {
    doc.get(n, k).map(|v| v.into_owned())
}

fn f(doc: &Document, n: NodeId, k: &str) -> Option<f32> {
    doc.get(n, k).and_then(|v| v.trim().parse().ok())
}

fn layer(doc: &Document, l: NodeId) -> FoliageLayer {
    let defaults = doc.find(l, "foliageStateDefaults").map_or_else(FoliageSize::default, |d| FoliageSize {
        width: f(doc, d, "width").unwrap_or(1.0),
        height: f(doc, d, "height").unwrap_or(1.0),
        width_variance: f(doc, d, "widthVariance").unwrap_or(0.0),
        height_variance: f(doc, d, "heightVariance").unwrap_or(0.0),
        horizontal_position_variance: f(doc, d, "horizontalPositionVariance").unwrap_or(0.0),
    });
    let lod_defaults = doc
        .children(l)
        .filter(|&d| doc.tag(d) == "foliageLodDefaults")
        .enumerate()
        .map(|(i, d)| FoliageLodDefaults {
            lod: doc.get(d, "lod").and_then(|v| v.trim().parse().ok()).unwrap_or(i as u32),
            view_distance: f(doc, d, "viewDistance").unwrap_or(if i == 0 { 20.0 } else { 80.0 }),
            blend_out_distance: f(doc, d, "blendOutDistance").unwrap_or(2.0),
        })
        .collect();
    let states = doc
        .children(l)
        .filter(|&st| doc.tag(st) == "foliageState")
        .map(|st| FoliageState {
            name: s(doc, st, "name").unwrap_or_default(),
            blocks_per_unit: f(doc, st, "numBlocksPerUnit"),
            width: f(doc, st, "width"),
            height: f(doc, st, "height"),
            width_variance: f(doc, st, "widthVariance"),
            height_variance: f(doc, st, "heightVariance"),
            distance_map: s(doc, st, "distanceMap"),
            harvest_ready: s(doc, st, "isHarvestReady").is_some_and(|v| v.trim().eq_ignore_ascii_case("true")),
            shapes: doc
                .children(st)
                .filter(|&sh| doc.tag(sh) == "foliageShape")
                .map(|sh| FoliageShape {
                    probability: f(doc, sh, "probability").unwrap_or(1.0),
                    lods: doc
                        .children(sh)
                        .filter(|&x| doc.tag(x) == "foliageLod")
                        .map(|x| FoliageLod { block_shape: s(doc, x, "blockShape").unwrap_or_default(), view_distance: f(doc, x, "viewDistance") })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    let sep = s(doc, l, "plantSeparation").map(|v| crate::shader_xml::parse_floats(&v)).filter(|v| !v.is_empty());
    FoliageLayer {
        name: s(doc, l, "name"),
        channel_offset: doc.get(l, "densityMapChannelOffset").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
        num_channels: doc.get(l, "numDensityMapChannels").and_then(|v| v.trim().parse().ok()).unwrap_or(4),
        blocks_per_unit: f(doc, l, "numBlocksPerUnit"),
        plant_separation: sep.map(|v| [v[0], *v.get(1).unwrap_or(&v[0])]),
        shape_source: s(doc, l, "shapeSource").unwrap_or_default(),
        aligns_to_sun: doc.get_raw(l, "alignsToSun") == Some("true"),
        defaults,
        lod_defaults,
        states,
    }
}

/// GIANTS-Indexpfad `0>1|2|0` → `[0, 1, 2, 0]`: erste Zahl = Wurzelknoten der Szene, danach Kindindizes.
pub fn parse_index_path(s: &str) -> Option<Vec<u32>> {
    let (root, rest) = s.trim().split_once('>').unwrap_or((s.trim(), ""));
    let mut out = vec![root.trim().parse().ok()?];
    for p in rest.split('|').map(str::trim).filter(|p| !p.is_empty()) {
        out.push(p.parse().ok()?);
    }
    Some(out)
}

/// `shapeSource` relativ zur XML-Datei.
pub fn shape_source_path(xml: &Path, layer: &FoliageLayer) -> PathBuf {
    xml.parent().unwrap_or(Path::new("")).join(&layer.shape_source)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEAT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<foliageType>
    <fruitType name="wheat"/>
    <!-- 1 0 0 0 - invisible <foliageState name="x"/> -->
    <foliageLayer densityMapChannelOffset="0" numDensityMapChannels="4" numBlocksPerUnit="1.8" shapeSource="wheat.i3d" alignsToSun="false">
        <foliageStateDefaults distanceMapLayer="1" width="1.0" height="1.0" widthVariance="0.2" heightVariance="0.3" horizontalPositionVariance="0.5"/>
        <foliageLodDefaults lod="0" viewDistance="18" blendOutDistance="2"/>
        <foliageLodDefaults lod="1" viewDistance="80" blendOutDistance="3"/>
        <foliageState name="invisible"/>
        <foliageState name="greenSmall" numBlocksPerUnit="3.2">
            <foliageShape>
                <foliageLod blockShape="0>0|0"/>
                <foliageLod blockShape="0>1|0" viewDistance="60"/>
            </foliageShape>
        </foliageState>
        <foliageState name="harvestReady" width="1.3">
            <foliageShape probability="120"><foliageLod blockShape="0>0|3"/></foliageShape>
            <foliageShape probability="0.1"><foliageLod blockShape="0>0|4"/></foliageShape>
        </foliageState>
    </foliageLayer>
    <foliageLayer name="haulm" densityMapChannelOffset="4" numDensityMapChannels="1" plantSeparation="0.75 0.65" shapeSource="haulm.i3d">
        <foliageState name="haulm"><foliageShape><foliageLod blockShape="0>0"/></foliageShape></foliageState>
    </foliageLayer>
</foliageType>"#;

    #[test]
    fn parses_layers_states_and_defaults() {
        let x = FoliageXml::parse(WHEAT).unwrap();
        assert_eq!(x.layers.len(), 2);
        let l = &x.layers[0];
        assert_eq!((l.channel_offset, l.num_channels, l.blocks_per_unit, l.shape_source.as_str()), (0, 4, Some(1.8), "wheat.i3d"));
        assert_eq!(l.states.len(), 3, "Kommentare zählen nicht");
        assert!(l.state(0).is_none());
        assert_eq!(l.state(1).unwrap().name, "invisible");
        assert!(l.state(1).unwrap().shapes.is_empty());
        let gs = l.state(2).unwrap();
        assert_eq!(gs.shapes[0].lods.len(), 2);
        let e = l.effective(gs);
        assert!((e.spacing[0] - 1.0 / 3.2).abs() < 1e-6);
        assert_eq!(e.size.height_variance, 0.3);
        assert_eq!(l.lod_distance(&gs.shapes[0].lods[0], 0), (18.0, 2.0));
        assert_eq!(l.lod_distance(&gs.shapes[0].lods[1], 1), (60.0, 3.0), "Override am foliageLod");
        let hr = l.state(3).unwrap();
        assert_eq!(l.effective(hr).size.width, 1.3);
        assert!((l.effective(hr).spacing[1] - 1.0 / 1.8).abs() < 1e-6);
        assert_eq!(hr.shapes.iter().map(|s| s.probability).collect::<Vec<_>>(), [120.0, 0.1]);
        let h = &x.layers[1];
        assert_eq!((h.name.as_deref(), h.channel_offset, h.num_channels), (Some("haulm"), 4, 1));
        assert_eq!(h.effective(&h.states[0]).spacing, [0.75, 0.65]);
    }

    #[test]
    fn index_paths() {
        assert_eq!(parse_index_path("0>0|1"), Some(vec![0, 0, 1]));
        assert_eq!(parse_index_path("0>1|2|0"), Some(vec![0, 1, 2, 0]));
        assert_eq!(parse_index_path(" 1 > 3 "), Some(vec![1, 3]));
        assert_eq!(parse_index_path("0"), Some(vec![0]));
        assert_eq!(parse_index_path("x>1"), None);
    }
}
