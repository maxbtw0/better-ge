//! Textur-Layer des Terrains (`<TerrainTransformGroup>` → `<Layers>`), nur lesend.
//!
//! ```xml
//! <Layers>
//!   <Layer name="grass01" detailMapId="25" normalMapId="26" heightMapId="27" displacementMapId="28"
//!          unitSize="2" blendContrast="0.2" weightMapId="24" …/>
//!   <OverlayLayer type="groundDetail" name="cultivated01" …/>
//!   <CombinedLayer name="GRASS" layers="grass01;grass02" noiseFrequency="2"/>
//! </Layers>
//! ```
//! Siehe `docs/format/terrain.md` („Textur-Layer“).

use std::path::PathBuf;

use crate::document::MapDocument;
use crate::graph::NodeKind;
use crate::NodeId;

/// Ein `<Layer>` (Bodentextur mit eigener Weight-Map).
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainLayer {
    pub name: String,
    /// `detailMapId` → Diffuse (sRGB).
    pub detail: Option<PathBuf>,
    /// `normalMapId`.
    pub normal: Option<PathBuf>,
    /// `heightMapId` (Höhe für das Überblenden).
    pub height: Option<PathBuf>,
    /// `weightMapId` → `*_weight.png` (8-bit grau).
    pub weight: Option<PathBuf>,
    /// Kachelgröße der Detailtextur in Metern (`unitSize`, Standard 1).
    pub unit_size: f32,
    /// `blendContrast` (Schärfe des Übergangs, Standard 0,2 [H]).
    pub blend_contrast: f32,
    /// File-Ids, die angegeben sind, aber kein `<File>` haben (Attributname, Id).
    pub unresolved: Vec<(&'static str, u32)>,
}

/// Ein `<CombinedLayer name layers="a;b" noiseFrequency>`: Malwerkzeug-Gruppe aus Varianten.
#[derive(Clone, Debug, PartialEq)]
pub struct CombinedLayer {
    pub name: String,
    /// Namen der `<Layer>` (Reihenfolge wie in der Datei).
    pub layers: Vec<String>,
    pub noise_frequency: f32,
}

/// Alle Textur-Layer eines Terrains.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainLayers {
    /// Das `<Layers>`-Element (Datenkind des TerrainTransformGroup).
    pub element: Option<NodeId>,
    /// `<Layer>` in Dokumentreihenfolge (Index = Layer-Index im Renderer).
    pub layers: Vec<TerrainLayer>,
    pub combined: Vec<CombinedLayer>,
    /// Anzahl `<OverlayLayer>` (Feld-Bodentypen; noch nicht dargestellt).
    pub overlay_count: usize,
    /// Terrain-Attribute für den Fern-Fallback: `lodBlendStart`, `lodBlendEnd` (m), `lodTextureSize` (px).
    pub lod_blend_start: Option<f32>,
    pub lod_blend_end: Option<f32>,
    pub lod_texture_size: Option<u32>,
    /// `noiseMap` des GIANTS-Terrain-Shaders (`defaultFilename` `$data/maps/textures/terrain/terrainNoise.png`,
    /// dirtValue / großflächige Helligkeitsvariation) [V terrainShader.xml].
    pub noise: Option<PathBuf>,
}

impl TerrainLayers {
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.layers.iter().position(|l| l.name == name)
    }

    /// Standard-Layer für Texel ohne Gewicht: erster Layer, dessen Name mit „grass“ beginnt
    /// (Groß-/Kleinschreibung egal), sonst Layer 0.
    pub fn default_fallback(&self) -> Option<usize> {
        if self.layers.is_empty() {
            return None;
        }
        Some(self.layers.iter().position(|l| l.name.to_ascii_lowercase().starts_with("grass")).unwrap_or(0))
    }

    /// Fallback nach Name (leer/unbekannt → [`Self::default_fallback`]).
    pub fn fallback_by_name(&self, name: &str) -> Option<usize> {
        self.index_of(name).or_else(|| self.default_fallback())
    }
}

impl MapDocument {
    /// Erster TerrainTransformGroup der Szene.
    pub fn terrain_node(&self) -> Option<NodeId> {
        self.nodes().iter().copied().find(|&n| self.kind(n) == NodeKind::TerrainTransformGroup)
    }

    /// Textur-Layer des (ersten) Terrains; `None` ohne Terrain.
    pub fn terrain_layers(&self) -> Option<TerrainLayers> {
        let terrain = self.terrain_node()?;
        let doc = self.document();
        let num = |id: NodeId, k: &str| doc.get(id, k).and_then(|v| v.trim().parse::<f32>().ok());
        let mut out = TerrainLayers {
            lod_blend_start: num(terrain, "lodBlendStart"),
            lod_blend_end: num(terrain, "lodBlendEnd"),
            lod_texture_size: num(terrain, "lodTextureSize").map(|v| v as u32),
            noise: Some(self.resolve_path("$data/maps/textures/terrain/terrainNoise.png")),
            ..Default::default()
        };
        let Some(layers) = doc.find(terrain, "Layers") else {
            return Some(out);
        };
        out.element = Some(layers);
        for c in doc.children(layers) {
            match doc.tag(c) {
                "Layer" => {
                    let mut unresolved = Vec::new();
                    let mut file = |attr: &'static str| -> Option<PathBuf> {
                        let id: u32 = doc.get(c, attr)?.trim().parse().ok()?;
                        match self.file(id) {
                            Some(f) => Some(f.path.clone()),
                            None => {
                                unresolved.push((attr, id));
                                None
                            }
                        }
                    };
                    let (detail, normal, height, weight) = (file("detailMapId"), file("normalMapId"), file("heightMapId"), file("weightMapId"));
                    out.layers.push(TerrainLayer {
                        name: doc.get(c, "name").map(|s| s.into_owned()).unwrap_or_default(),
                        detail,
                        normal,
                        height,
                        weight,
                        unit_size: num(c, "unitSize").filter(|v| *v > 0.0).unwrap_or(1.0),
                        blend_contrast: num(c, "blendContrast").unwrap_or(0.2),
                        unresolved,
                    });
                }
                "CombinedLayer" => out.combined.push(CombinedLayer {
                    name: doc.get(c, "name").map(|s| s.into_owned()).unwrap_or_default(),
                    layers: doc
                        .get(c, "layers")
                        .map(|s| s.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect())
                        .unwrap_or_default(),
                    noise_frequency: num(c, "noiseFrequency").unwrap_or(1.0),
                }),
                "OverlayLayer" => out.overlay_count += 1,
                _ => {}
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PathConfig;
    use std::path::Path;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="dem.png"/>
    <File fileId="2" filename="$data/maps/t/grass01_weight.png"/>
    <File fileId="3" filename="tex/grass01_diffuse.png"/>
    <File fileId="5" filename="tex/stone_diffuse.png"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" heightMapId="1" lodBlendStart="200" lodBlendEnd="300" lodTextureSize="2048" nodeId="1">
      <Layers>
        <LayerAttributes/>
        <Layer name="stone01" detailMapId="5" normalMapId="99" weightMapId="7" unitSize="4" blendContrast="0.5"/>
        <Layer name="grass01" detailMapId="3" weightMapId="2"/>
        <OverlayLayer type="groundDetail" name="cultivated01" detailMapId="3"/>
        <CombinedLayer name="GRASS" layers="grass01; grass02" noiseFrequency="2"/>
      </Layers>
    </TerrainTransformGroup>
  </Scene>
</i3D>"#;

    #[test]
    fn parses_layers_combined_and_files() {
        let d = i3dxml::Document::from_bytes(XML.as_bytes()).unwrap();
        let map = MapDocument::from_document(d, Some("C:/maps/t/t.i3d".into()), PathConfig::with_data_dir("C:/game/data"));
        let l = map.terrain_layers().unwrap();
        assert_eq!(l.layers.len(), 2);
        assert_eq!(l.overlay_count, 1);
        assert_eq!((l.lod_blend_start, l.lod_blend_end, l.lod_texture_size), (Some(200.0), Some(300.0), Some(2048)));
        let s = &l.layers[0];
        assert_eq!((s.name.as_str(), s.unit_size, s.blend_contrast), ("stone01", 4.0, 0.5));
        assert!(s.detail.as_ref().unwrap().ends_with("tex/stone_diffuse.png"));
        assert_eq!(s.normal, None);
        assert_eq!(s.unresolved, vec![("normalMapId", 99), ("weightMapId", 7)], "fehlende <File> werden gemeldet");
        let g = &l.layers[1];
        assert_eq!((g.unit_size, g.blend_contrast), (1.0, 0.2), "Standardwerte");
        assert_eq!(g.weight.as_deref(), Some(Path::new("C:/game/data/maps/t/grass01_weight.png")), "$data aufgelöst");
        assert_eq!(l.combined, vec![CombinedLayer { name: "GRASS".into(), layers: vec!["grass01".into(), "grass02".into()], noise_frequency: 2.0 }]);
        assert_eq!(l.default_fallback(), Some(1), "erster grass*-Layer");
        assert_eq!(l.fallback_by_name("stone01"), Some(0));
        assert_eq!(l.fallback_by_name("gibtsnicht"), Some(1));
    }

    #[test]
    fn terrain_without_layers() {
        let xml = r#"<i3D name="t"><Scene><TerrainTransformGroup name="t" nodeId="1"/></Scene></i3D>"#;
        let map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
        let l = map.terrain_layers().unwrap();
        assert!(l.layers.is_empty() && l.element.is_none());
        assert_eq!(l.default_fallback(), None);
        let xml = r#"<i3D name="t"><Scene><TransformGroup name="x" nodeId="1"/></Scene></i3D>"#;
        let map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
        assert!(map.terrain_layers().is_none());
    }

    /// mapUS: 86 Layer (43 Paare 01/02), 43 CombinedLayer, alle Dateien vorhanden (`.png` → `.dds`).
    #[test]
    fn map_us_layers() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !p.exists() {
            return;
        }
        let map = MapDocument::open(&p).unwrap();
        let l = map.terrain_layers().unwrap();
        assert_eq!(l.layers.len(), 86);
        assert_eq!(l.combined.len(), 43);
        assert_eq!(l.overlay_count, 37);
        assert_eq!(l.lod_blend_start, Some(200.0));
        assert!(l.layers.iter().all(|x| x.unresolved.is_empty() && x.weight.is_some() && x.detail.is_some()));
        // Jeder CombinedLayer verweist auf existierende Layer
        for c in &l.combined {
            assert_eq!(c.layers.len(), 2, "{}", c.name);
            assert!(c.layers.iter().all(|n| l.index_of(n).is_some()), "{}", c.name);
        }
        let g = &l.layers[l.index_of("grass01").unwrap()];
        assert_eq!((g.unit_size, g.blend_contrast), (2.0, 0.2));
        assert!(g.weight.as_ref().unwrap().ends_with("maps/mapUS/data/grass01_weight.png"));
        assert_eq!(l.default_fallback(), l.index_of("grass01"));
        // Dateien im Basegame (nur wenn installiert)
        if g.weight.as_ref().unwrap().exists() {
            let missing: Vec<_> = l
                .layers
                .iter()
                .flat_map(|x| [&x.detail, &x.normal, &x.height])
                .flatten()
                .filter(|p| !p.with_extension("dds").exists() && !p.exists())
                .collect();
            assert!(missing.is_empty(), "{missing:?}");
        }
    }
}
