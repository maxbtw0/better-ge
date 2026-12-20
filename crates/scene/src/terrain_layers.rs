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
    /// Das `<Layer>`-Element.
    pub node: Option<NodeId>,
    pub name: String,
    /// `detailMapId` → Diffuse (sRGB).
    pub detail: Option<PathBuf>,
    /// `normalMapId`.
    pub normal: Option<PathBuf>,
    /// `heightMapId` (Höhe für das Überblenden).
    pub height: Option<PathBuf>,
    /// `displacementMapId` (Geometrie-Verschiebung nahe der Kamera, 0,5 = neutral).
    pub displacement: Option<PathBuf>,
    /// `displacementMaxHeight` (m, Standard 0).
    pub displacement_max_height: f32,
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
    /// Das `<CombinedLayer>`-Element.
    pub node: Option<NodeId>,
    pub name: String,
    /// Namen der `<Layer>` (Reihenfolge wie in der Datei).
    pub layers: Vec<String>,
    pub noise_frequency: f32,
}

/// Ein `<OverlayLayer type name …>`: Textur des Feldbodens (`groundDetail`), von Spritzmitteln (`spray`) oder
/// Sonderfälle (`custom`, z. B. Pflugschar). Keine Weight-Map – gemalt wird über die DetailLayer-Density-Map.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayLayer {
    pub name: String,
    /// `type`: `groundDetail`, `spray`, `custom`.
    pub kind: String,
    pub detail: Option<PathBuf>,
    pub normal: Option<PathBuf>,
    /// `heightMapId` (Relief für Parallax, 0,5 = neutral [V terrainShader.xml processHeightmapPixel]).
    pub height: Option<PathBuf>,
    /// `displacementMapId` (Geometrie-Verschiebung, mapUS BC4 32², 0,5 = neutral).
    pub displacement: Option<PathBuf>,
    pub unit_size: f32,
    pub blend_contrast: f32,
    /// `noiseScale`: Rauschen am Übergang zum Grundterrain [V terrainShader.xml].
    pub noise_scale: f32,
    /// `displacementMaxHeight` (m).
    pub displacement_max_height: f32,
    pub unresolved: Vec<(&'static str, u32)>,
}

/// Ein `<CombinedOverlayLayer name type layers="a;b" customLayer>`.
#[derive(Clone, Debug, PartialEq)]
pub struct CombinedOverlayLayer {
    pub name: String,
    pub kind: String,
    /// Namen der `<OverlayLayer>` (Varianten 01/02).
    pub layers: Vec<String>,
    pub custom_layer: Option<String>,
}

/// `<DistanceTexture match="typ;winkel;spray" fileId>` (`*` = beliebig).
#[derive(Clone, Debug, PartialEq)]
pub struct DistanceTexture {
    pub matches: [Option<u32>; 3],
    pub path: Option<PathBuf>,
}

/// Der `<DetailLayer>` mit dem Feldboden (`channelOverlayTypes` enthält `groundDetail`, mapUS: `terrainDetail`).
#[derive(Clone, Debug, PartialEq)]
pub struct GroundDetailDef {
    /// Name des DetailLayer (= Name der Data Plane).
    pub name: String,
    pub file_id: u32,
    /// `combinedValuesChannels` "erster Kanal, Anzahl, –" je Gruppe; Reihenfolge = Typ, Winkel, Spray, Wasser
    /// (GIANTS `terrainDetailShifts` x/y/z/w).
    pub channels: Vec<(u32, u32)>,
    /// `channelOverlayTypes` je Gruppe (leer = kein Overlay, z. B. Winkel).
    pub overlay_types: Vec<String>,
    pub view_distance: f32,
    pub blend_out_distance: f32,
    pub distance_textures: Vec<DistanceTexture>,
}

/// `<DisplacementLayer name size tileSize numChannels cellSize viewDistance blendOutDistance maxHeight>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplacementLayerDef {
    /// Volle Verschiebung bis `view_distance − blend_out_distance`, danach linear auf 0 (m).
    pub view_distance: f32,
    pub blend_out_distance: f32,
    /// `maxHeight` (m) – Grenze der Laufzeit-Displacement-Map [H: Bedeutung].
    pub max_height: f32,
}

/// Standardkanäle des FS25-Feldbodens (`maps_fieldGround.xml`): Typ 0+4, Winkel 4+3, Spray 7+3, Wasser 10+1.
pub const DEFAULT_GROUND_CHANNELS: [(u32, u32); 4] = [(0, 4), (4, 3), (7, 3), (10, 1)];

impl GroundDetailDef {
    /// Kanäle der Gruppe `group` (0 = Typ, 1 = Winkel, 2 = Spray, 3 = Wasser).
    pub fn channel(&self, group: usize) -> (u32, u32) {
        self.channels.get(group).copied().unwrap_or(DEFAULT_GROUND_CHANNELS[group.min(3)])
    }

    /// Distanz-Textur für (Typ, Winkel, Spray): passender Eintrag mit den meisten festen Feldern, bei Gleichstand
    /// der erste [H: Engine-Regel nicht dokumentiert; ergibt z. B. 1;*;1 → stubbleTillageFertilized vor *;*;1].
    pub fn distance_texture(&self, ground: u32, angle: u32, spray: u32) -> Option<&PathBuf> {
        let v = [ground, angle, spray];
        let mut best: Option<(usize, &DistanceTexture)> = None;
        for d in &self.distance_textures {
            if d.matches.iter().zip(v).any(|(m, x)| m.is_some_and(|m| m != x)) {
                continue;
            }
            let spec = d.matches.iter().filter(|m| m.is_some()).count();
            if best.is_none_or(|(b, _)| spec > b) {
                best = Some((spec, d));
            }
        }
        best.and_then(|(_, d)| d.path.as_ref())
    }
}

/// Typ eines `<LayerAttribute>` (Werte im `attributes`-Attribut der `<Layer>`, durch Leerzeichen getrennt).
#[derive(Clone, Debug, PartialEq)]
pub enum LayerAttributeKind {
    /// `float_linearRGB`: drei Zahlen (linear).
    Color,
    Float { min: Option<f32>, max: Option<f32> },
    /// `enum`: (Name, Wert) aus `enumValues="field:0;dirt:1;…"`.
    Enum(Vec<(String, i32)>),
}

/// Ein `<LayerAttribute name type …>` aus `<LayerAttributes>`.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerAttributeDef {
    pub name: String,
    pub kind: LayerAttributeKind,
}

impl LayerAttributeDef {
    /// Anzahl Zahlen im `attributes`-Wert.
    pub fn width(&self) -> usize {
        match self.kind {
            LayerAttributeKind::Color => 3,
            _ => 1,
        }
    }
}

/// Zerlegt `attributes` nach den Definitionen: je Definition ihre Zahlen (fehlende = 0).
pub fn split_layer_attributes(defs: &[LayerAttributeDef], value: &str) -> Vec<Vec<f32>> {
    let mut it = value.split_ascii_whitespace().map(|v| v.parse::<f32>().unwrap_or(0.0));
    defs.iter().map(|d| (0..d.width()).map(|_| it.next().unwrap_or(0.0)).collect()).collect()
}

/// Gegenstück zu [`split_layer_attributes`] (Zahlen wie GE: kürzeste Darstellung, höchstens 3 Nachkommastellen).
pub fn join_layer_attributes(values: &[Vec<f32>]) -> String {
    values.iter().flatten().map(|v| fmt_attr(*v)).collect::<Vec<_>>().join(" ")
}

fn fmt_attr(v: f32) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// Alle Textur-Layer eines Terrains.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainLayers {
    /// Das `<Layers>`-Element (Datenkind des TerrainTransformGroup).
    pub element: Option<NodeId>,
    /// `<Layer>` in Dokumentreihenfolge (Index = Layer-Index im Renderer).
    pub layers: Vec<TerrainLayer>,
    pub combined: Vec<CombinedLayer>,
    /// `<LayerAttributes>`: Bedeutung der Zahlen im `attributes`-Wert der `<Layer>`.
    pub attribute_defs: Vec<LayerAttributeDef>,
    /// `<OverlayLayer>` in Dokumentreihenfolge (Index = Overlay-Index im Renderer).
    pub overlays: Vec<OverlayLayer>,
    pub combined_overlays: Vec<CombinedOverlayLayer>,
    /// Feldboden-DetailLayer (`None` ohne `groundDetail`).
    pub ground: Option<GroundDetailDef>,
    /// `<DisplacementLayer viewDistance blendOutDistance maxHeight>` (Geometrie-Verschiebung nahe der Kamera).
    pub displacement: Option<DisplacementLayerDef>,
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

    pub fn overlay_index(&self, name: &str) -> Option<usize> {
        self.overlays.iter().position(|l| l.name == name)
    }

    /// CombinedOverlayLayer zum Wert `value` (≥ 1) der DetailLayer-Gruppe `group`: der `value`-te
    /// CombinedOverlayLayer vom Typ `channelOverlayTypes[group]` in Dokumentreihenfolge. [H, gestützt: mapUS
    /// GroundType-Optionen 1–15 und Spraytypen 1–6 stimmen namentlich mit `maps_fieldGround.xml` überein.]
    pub fn overlay_for_value(&self, group: usize, value: u32) -> Option<&CombinedOverlayLayer> {
        let kind = self.ground.as_ref()?.overlay_types.get(group).filter(|k| !k.is_empty())?;
        if value == 0 {
            return None;
        }
        self.combined_overlays.iter().filter(|c| &c.kind == kind).nth(value as usize - 1)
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
        let resolve = |c: NodeId, attr: &'static str, unresolved: &mut Vec<(&'static str, u32)>| -> Option<PathBuf> {
            let id: u32 = doc.get(c, attr)?.trim().parse().ok()?;
            match self.file(id) {
                Some(f) => Some(f.path.clone()),
                None => {
                    unresolved.push((attr, id));
                    None
                }
            }
        };
        let text = |c: NodeId, k: &str| doc.get(c, k).map(|s| s.into_owned()).unwrap_or_default();
        let list = |c: NodeId, k: &str| -> Vec<String> {
            doc.get(c, k).map(|s| s.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()).unwrap_or_default()
        };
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
                    let displacement = file("displacementMapId");
                    out.layers.push(TerrainLayer {
                        node: Some(c),
                        name: doc.get(c, "name").map(|s| s.into_owned()).unwrap_or_default(),
                        detail,
                        normal,
                        height,
                        displacement,
                        displacement_max_height: num(c, "displacementMaxHeight").unwrap_or(0.0),
                        weight,
                        unit_size: num(c, "unitSize").filter(|v| *v > 0.0).unwrap_or(1.0),
                        blend_contrast: num(c, "blendContrast").unwrap_or(0.2),
                        unresolved,
                    });
                }
                "LayerAttributes" => {
                    for a in doc.children(c).filter(|&a| doc.tag(a) == "LayerAttribute") {
                        let kind = match doc.get(a, "type").as_deref() {
                            Some("float_linearRGB") => LayerAttributeKind::Color,
                            Some("enum") => LayerAttributeKind::Enum(
                                text(a, "enumValues")
                                    .split(';')
                                    .filter_map(|e| {
                                        let (n, v) = e.split_once(':')?;
                                        Some((n.trim().to_string(), v.trim().parse().ok()?))
                                    })
                                    .collect(),
                            ),
                            _ => LayerAttributeKind::Float { min: num(a, "minValue"), max: num(a, "maxValue") },
                        };
                        out.attribute_defs.push(LayerAttributeDef { name: text(a, "name"), kind });
                    }
                }
                "CombinedLayer" => out.combined.push(CombinedLayer {
                    node: Some(c),
                    name: doc.get(c, "name").map(|s| s.into_owned()).unwrap_or_default(),
                    layers: doc
                        .get(c, "layers")
                        .map(|s| s.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect())
                        .unwrap_or_default(),
                    noise_frequency: num(c, "noiseFrequency").unwrap_or(1.0),
                }),
                "OverlayLayer" => {
                    let mut unresolved = Vec::new();
                    let (detail, normal, height) =
                        (resolve(c, "detailMapId", &mut unresolved), resolve(c, "normalMapId", &mut unresolved), resolve(c, "heightMapId", &mut unresolved));
                    let displacement = resolve(c, "displacementMapId", &mut unresolved);
                    out.overlays.push(OverlayLayer {
                        name: text(c, "name"),
                        kind: text(c, "type"),
                        detail,
                        normal,
                        height,
                        displacement,
                        unit_size: num(c, "unitSize").filter(|v| *v > 0.0).unwrap_or(1.0),
                        blend_contrast: num(c, "blendContrast").unwrap_or(0.5),
                        noise_scale: num(c, "noiseScale").unwrap_or(0.5),
                        displacement_max_height: num(c, "displacementMaxHeight").unwrap_or(0.0),
                        unresolved,
                    });
                }
                "CombinedOverlayLayer" => out.combined_overlays.push(CombinedOverlayLayer {
                    name: text(c, "name"),
                    kind: text(c, "type"),
                    layers: list(c, "layers"),
                    custom_layer: doc.get(c, "customLayer").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                }),
                "DisplacementLayer" if out.displacement.is_none() => {
                    out.displacement = Some(DisplacementLayerDef {
                        view_distance: num(c, "viewDistance").unwrap_or(25.0),
                        blend_out_distance: num(c, "blendOutDistance").unwrap_or(5.0),
                        max_height: num(c, "maxHeight").unwrap_or(0.2),
                    });
                }
                "DetailLayer" if out.ground.is_none() => {
                    let overlay_types: Vec<String> =
                        doc.get(c, "channelOverlayTypes").map(|s| s.split(';').map(|t| t.trim().to_string()).collect()).unwrap_or_default();
                    if !overlay_types.iter().any(|t| t == "groundDetail") {
                        continue;
                    }
                    let Some(file_id) = doc.get(c, "densityMapId").and_then(|v| v.trim().parse().ok()) else { continue };
                    let channels = doc
                        .get(c, "combinedValuesChannels")
                        .map(|s| {
                            s.split(';')
                                .filter_map(|g| {
                                    let mut it = g.split_whitespace().map(|v| v.parse::<u32>().ok());
                                    Some((it.next()??, it.next()??))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let distance_textures = doc
                        .children(c)
                        .filter(|&d| doc.tag(d) == "DistanceTexture")
                        .map(|d| {
                            let mut m = [None; 3];
                            for (k, part) in text(d, "match").split(';').take(3).enumerate() {
                                m[k] = part.trim().parse().ok();
                            }
                            DistanceTexture { matches: m, path: resolve(d, "fileId", &mut Vec::new()) }
                        })
                        .collect();
                    out.ground = Some(GroundDetailDef {
                        name: text(c, "name"),
                        file_id,
                        channels,
                        overlay_types,
                        view_distance: num(c, "viewDistance").unwrap_or(75.0),
                        blend_out_distance: num(c, "blendOutDistance").unwrap_or(5.0),
                        distance_textures,
                    });
                }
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
        assert_eq!(l.overlays.len(), 1);
        assert_eq!((l.overlays[0].kind.as_str(), l.overlays[0].unit_size, l.overlays[0].blend_contrast), ("groundDetail", 1.0, 0.5));
        assert_eq!((l.lod_blend_start, l.lod_blend_end, l.lod_texture_size), (Some(200.0), Some(300.0), Some(2048)));
        let s = &l.layers[0];
        assert_eq!((s.name.as_str(), s.unit_size, s.blend_contrast), ("stone01", 4.0, 0.5));
        assert!(s.detail.as_ref().unwrap().ends_with("tex/stone_diffuse.png"));
        assert_eq!(s.normal, None);
        assert_eq!(s.unresolved, vec![("normalMapId", 99), ("weightMapId", 7)], "fehlende <File> werden gemeldet");
        let g = &l.layers[1];
        assert_eq!((g.unit_size, g.blend_contrast), (1.0, 0.2), "Standardwerte");
        assert_eq!(g.weight.as_deref(), Some(Path::new("C:/game/data/maps/t/grass01_weight.png")), "$data aufgelöst");
        assert_eq!(l.combined, vec![CombinedLayer { node: l.combined[0].node, name: "GRASS".into(), layers: vec!["grass01".into(), "grass02".into()], noise_frequency: 2.0 }]);
        assert_eq!(l.default_fallback(), Some(1), "erster grass*-Layer");
        assert_eq!(l.fallback_by_name("stone01"), Some(0));
        assert_eq!(l.fallback_by_name("gibtsnicht"), Some(1));
    }

    #[test]
    fn parses_ground_detail_layer() {
        let xml = r#"<i3D name="t"><Files><File fileId="9" filename="data/ground.png"/><File fileId="4" filename="d.png"/></Files>
<Scene><TerrainTransformGroup name="t" nodeId="1"><Layers>
<OverlayLayer type="groundDetail" name="a01" detailMapId="4" unitSize="3" noiseScale="0.25" displacementMaxHeight="0.2"/>
<OverlayLayer type="spray" name="s" detailMapId="4"/>
<CombinedOverlayLayer name="a" type="groundDetail" layers="a01;a02" customLayer="x"/>
<CombinedOverlayLayer name="s" type="spray" layers="s"/>
<DetailLayer name="other" densityMapId="9" channelOverlayTypes=""/>
<DetailLayer name="terrainDetail" densityMapId="9" combinedValuesChannels="0 3 0;3 2 0" channelOverlayTypes="groundDetail;;spray" viewDistance="50">
  <DistanceTexture match="*;*;1" fileId="4"/><DistanceTexture match="1;*;0" fileId="77"/>
</DetailLayer></Layers></TerrainTransformGroup></Scene></i3D>"#;
        let map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), Some("C:/m/t.i3d".into()), PathConfig::default());
        let l = map.terrain_layers().unwrap();
        assert_eq!(l.overlays.len(), 2);
        let o = &l.overlays[0];
        assert_eq!((o.unit_size, o.noise_scale, o.displacement_max_height), (3.0, 0.25, 0.2));
        let g = l.ground.as_ref().unwrap();
        assert_eq!((g.name.as_str(), g.file_id, g.view_distance, g.blend_out_distance), ("terrainDetail", 9, 50.0, 5.0));
        assert_eq!(g.channels, vec![(0, 3), (3, 2)]);
        assert_eq!((g.channel(1), g.channel(2), g.channel(3)), ((3, 2), (7, 3), (10, 1)), "fehlende Gruppen → FS25-Standard");
        assert_eq!(l.overlay_for_value(0, 1).map(|c| c.name.as_str()), Some("a"));
        assert_eq!(l.overlay_for_value(2, 1).map(|c| c.name.as_str()), Some("s"));
        assert_eq!(l.overlay_for_value(0, 2), None);
        assert!(g.distance_texture(5, 3, 1).unwrap().ends_with("d.png"));
        assert_eq!(g.distance_texture(1, 0, 0), None, "fileId ohne <File>");
        assert_eq!(g.distance_texture(2, 0, 0), None);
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
        assert_eq!(l.overlays.len(), 37);
        assert_eq!(l.combined_overlays.len(), 21);
        assert!(l.overlays.iter().all(|o| o.unresolved.is_empty() && o.detail.is_some() && o.normal.is_some() && o.height.is_some() && o.displacement.is_some()));
        assert_eq!(l.displacement, Some(DisplacementLayerDef { view_distance: 25.0, blend_out_distance: 5.0, max_height: 0.2 }));
        let g = l.ground.as_ref().expect("terrainDetail");
        assert_eq!((g.name.as_str(), g.file_id), ("terrainDetail", 614));
        assert_eq!(g.channels, vec![(0, 4), (4, 3), (7, 3), (10, 1)]);
        assert_eq!(g.overlay_types, vec!["groundDetail".to_string(), String::new(), "spray".to_string()]);
        assert_eq!(g.distance_textures.len(), 26);
        let dist = |t, s| g.distance_texture(t, 0, s).map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(dist(1, 0).as_deref(), Some("stubbleTillage_distance_diffuse.png"));
        assert_eq!(dist(1, 1).as_deref(), Some("stubbleTillageFertilized_distance_diffuse.png"), "spezifischster Eintrag");
        assert_eq!(dist(2, 1).as_deref(), Some("fertilizer_distance_diffuse.png"), "*;*;1");
        assert_eq!(dist(15, 0), None);
        // GroundType-Wert → CombinedOverlayLayer in Dokumentreihenfolge = Reihenfolge in maps_fieldGround.xml
        let names: Vec<&str> = (1..=15).map(|v| l.overlay_for_value(0, v).unwrap().name.as_str()).collect();
        assert_eq!(
            names,
            [
                "stubbleTillage", "cultivated", "seedbed", "plowed", "rolledSeedbed", "ridge", "sown", "directSown", "planted", "ridgeSown",
                "rollerLines", "harvestReady", "harvestReadyOther", "grass", "grassCut"
            ]
        );
        assert!(l.overlay_for_value(0, 16).is_none() && l.overlay_for_value(0, 0).is_none() && l.overlay_for_value(1, 1).is_none());
        let spray: Vec<&str> = (1..=6).map(|v| l.overlay_for_value(2, v).unwrap().name.as_str()).collect();
        assert_eq!(spray, ["fertilizer", "manure", "liquidManure", "lime", "strawChopper", "maizeChopper"]);
        assert_eq!(l.overlay_for_value(0, 4).unwrap().custom_layer.as_deref(), Some("plowShare"));
        for c in &l.combined_overlays {
            assert!(c.layers.iter().all(|n| l.overlay_index(n).is_some()), "{}", c.name);
        }
        assert_eq!(l.lod_blend_start, Some(200.0));
        assert!(l.layers.iter().all(|x| x.unresolved.is_empty() && x.weight.is_some() && x.detail.is_some()));
        // Jeder CombinedLayer verweist auf existierende Layer
        for c in &l.combined {
            assert_eq!(c.layers.len(), 2, "{}", c.name);
            assert!(c.layers.iter().all(|n| l.index_of(n).is_some()), "{}", c.name);
        }
        let g = &l.layers[l.index_of("grass01").unwrap()];
        assert_eq!((g.unit_size, g.blend_contrast, g.displacement_max_height), (2.0, 0.2, 0.25));
        assert!(l.layers.iter().all(|x| x.displacement.is_some()));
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
