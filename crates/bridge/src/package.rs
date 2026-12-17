//! Austauschpaket Better GE ⇄ Blender (Format siehe `docs/format/blender-bridge.md`).
//!
//! Ein Paket ist ein Ordner mit `manifest.json` und je Mesh einer Binärdatei aus Little-Endian-Puffern
//! (`f32`/`i32`), deren Lage die [`Section`]s im Manifest beschreiben. Blender liest sie mit `numpy.frombuffer`.
//! Der Rückweg liegt in `return/<seq>/` mit demselben Aufbau ([`ReturnManifest`]); `done` markiert ein fertig
//! geschriebenes Rückpaket.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::BridgeError;

/// Formatversion von Paket und Rückpaket.
pub const FORMAT: u32 = 2;

/// Uid der Wurzel in Blender (Empty `BetterGE`, dreht GIANTS-Y-oben nach Blender-Z-oben).
pub const ROOT_UID: &str = "root";

// ---------------------------------------------------------------------------------------------
// Hinweg
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub session: String,
    /// Pfad der Map (Anzeige).
    pub map_path: String,
    pub map_name: String,
    /// Absoluter Ordner für Rückpakete.
    pub return_dir: String,
    /// `$data`-Ordner der Spielinstallation (Dateiauswahl in Blender).
    pub data_dir: String,
    /// Ordner der i3d (relative Dateinamen).
    pub map_dir: String,
    /// Nodes in Vorordnung (Eltern vor Kindern); Proxies zuerst.
    pub nodes: Vec<NodeOut>,
    pub meshes: Vec<MeshOut>,
    /// Splines (`.i3d.shapes` Typ 2/6) exportierter Shapes.
    #[serde(default)]
    pub curves: Vec<CurveOut>,
    /// Alle Materialien der Map (`used` = von exportierten Shapes benutzt).
    pub materials: Vec<MaterialOut>,
    pub shaders: Vec<ShaderOut>,
    pub schema: Vec<FieldOut>,
}

/// Ein Szenen-Node. `uid`: `n<arena>` (bearbeitbar) oder `p<arena>` (Proxy: nur Bezugspunkt, z. B. Eltern einer
/// ausgewählten Gruppe oder Bone außerhalb der Auswahl; wird nicht zurückgeschrieben).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NodeOut {
    pub uid: String,
    pub tag: String,
    pub name: String,
    /// uid des Eltern-Nodes (`None` = Wurzel).
    pub parent: Option<String>,
    pub proxy: bool,
    pub translation: [f32; 3],
    /// Grad, Euler XYZ (wie i3d und Blender `XYZ`).
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    /// Attribute (ohne Struktur-Attribute), typisiert.
    pub attrs: Vec<AttrOut>,
    /// uid des Meshes (`s<shapeId>`) für Shapes mit Mesh-Entity.
    pub mesh: Option<String>,
    /// uid der Spline (`s<shapeId>`) für Shapes mit Spline-Entity.
    #[serde(default)]
    pub curve: Option<String>,
    /// Material-uids je Subset (`materialIds`).
    pub materials: Vec<String>,
    /// Benutzerattribute (Name, Typ, Wert wie gespeichert).
    #[serde(default)]
    pub user_attrs: Vec<(String, String, String)>,
}

/// Spline: `cubic` (uniforme B-Spline, siehe [`scene::spline`]) oder `linear`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CurveOut {
    pub uid: String,
    pub shape_id: u32,
    pub name: String,
    pub kind: String,
    pub closed: bool,
    /// Control Vertices, lokal zum Node.
    pub points: Vec<[f32; 3]>,
}

/// Typisiertes Attribut. `kind`: `bool`, `float`, `int`, `hex`, `text`, `choice`, `color`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttrOut {
    pub name: String,
    pub kind: String,
    pub value: serde_json::Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MeshOut {
    pub uid: String,
    pub shape_id: u32,
    pub name: String,
    pub file: String,
    pub num_verts: u32,
    pub num_tris: u32,
    /// Anzahl Subsets (= Material-Slots).
    pub num_subsets: u32,
    pub uv_sets: u32,
    pub has_normals: bool,
    pub has_color: bool,
    pub has_generic: bool,
    /// `none`, `weighted`, `single` (Single Blend im Shape-Raum), `merged` (bone-lokale Vertices).
    pub skin: String,
    /// Bones (`skinBindNodeIds` in Reihenfolge) mit Bind-Matrix im Shape-Raum (spaltenweise).
    pub bones: Vec<BoneOut>,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BoneOut {
    /// uid des Bone-Nodes (`None` = nicht auflösbar).
    pub node: Option<String>,
    pub name: String,
    pub matrix: [f32; 16],
}

/// Puffer in einer Binärdatei: `count` Elemente zu `comps` Komponenten (`dtype` `f32` oder `i32`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    pub dtype: String,
    pub comps: u32,
    pub count: u32,
    /// Byte-Offset in der Datei.
    pub offset: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialOut {
    pub uid: String,
    pub material_id: u32,
    pub name: String,
    pub used: bool,
    /// Shader-Datei wie in der i3d (`$data/shaders/vehicleShader.xml`).
    pub shader: Option<String>,
    pub variation: Option<String>,
    /// `CustomParameter` (Name, Wert wie gespeichert).
    pub params: Vec<(String, String)>,
    /// Standard-Slots (`Texture`, `Normalmap`, …).
    pub textures: Vec<TextureOut>,
    /// `Custommap`s (Slot = Name).
    pub custom_maps: Vec<TextureOut>,
    /// Übrige Attribute des `<Material>` (`diffuseColor`, `alphaBlending`, …).
    pub attrs: Vec<(String, String)>,
    /// Material-Slot-Name (`.i3d.shapes`, je Subset): der häufigste nicht leere Name der Subsets mit diesem
    /// Material in der Map, sonst leer.
    #[serde(default)]
    pub slot_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextureOut {
    pub slot: String,
    /// Wie in der i3d.
    pub filename: String,
    /// Aufgelöste Datei (DDS bevorzugt), leer wenn nicht vorhanden.
    pub path: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShaderOut {
    pub filename: String,
    pub params: Vec<ShaderParamOut>,
    pub textures: Vec<ShaderTextureOut>,
    pub variations: Vec<ShaderVariationOut>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShaderParamOut {
    pub name: String,
    pub group: String,
    pub comps: u32,
    pub default: Vec<f32>,
    pub min: Option<String>,
    pub max: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShaderTextureOut {
    pub name: String,
    pub group: String,
    pub default: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShaderVariationOut {
    pub name: String,
    pub groups: Vec<String>,
}

/// Attribut-Schema für die Panels (aus [`scene::attributes::FIELDS`]).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FieldOut {
    pub name: String,
    pub label: String,
    /// `Transform`, `Form`, `Licht`, `Sichtbarkeit`.
    pub tab: String,
    pub kind: String,
    pub default: serde_json::Value,
    pub options: Vec<String>,
    /// `Any`, `Shape`, `Group`, `Light`.
    pub applies: String,
}

// ---------------------------------------------------------------------------------------------
// Rückweg
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReturnManifest {
    pub format: u32,
    pub session: String,
    pub seq: u64,
    pub objects: Vec<ObjectIn>,
    pub meshes: Vec<MeshIn>,
    #[serde(default)]
    pub curves: Vec<CurveIn>,
    pub materials: Vec<MaterialIn>,
    /// Was das Add-on nicht übertragen konnte (Modifier, Shape Keys, fremde Objekttypen, …).
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Add-on-Option „Identische Materialien zusammenfassen“: neue Materialien, die einem vorhandenen gleichen
    /// (Name egal), werden nach dem Anwenden mit diesem zusammengefasst. Aus: jedes Blender-Material bleibt eigenes.
    #[serde(default)]
    pub merge_materials: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ObjectIn {
    pub uid: String,
    /// Elementname für neue Objekte (Mesh/Kurve = `Shape`, Licht = `Light`, Kamera = `Camera`, Empty = Typ seiner
    /// Vorlage, sonst `TransformGroup`); bei bestehenden ignoriert.
    pub tag: String,
    /// uids der Objekte, aus denen dieses in Blender dupliziert wurde (nächste zuerst; Kopien von Kopien haben mehrere):
    /// nicht sichtbare Daten (Bones, Instanz-Parameter, shapeId von Navigationsmeshes, …) und unveränderte Attribute
    /// kommen von der ersten, die es in der Map gibt.
    #[serde(default)]
    pub sources: Vec<String>,
    pub name: String,
    /// uid des Eltern-Objekts (`None`/`root` = Szene, `p…` = Proxy).
    pub parent: Option<String>,
    /// Lokale Matrix relativ zum Eltern-Node (GIANTS-Raum, spaltenweise).
    pub matrix: [f32; 16],
    pub translation: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    /// `ge_`-Attribute (ohne Präfix).
    pub attrs: BTreeMap<String, serde_json::Value>,
    pub mesh: Option<String>,
    #[serde(default)]
    pub curve: Option<String>,
    /// Benutzerattribute (Name, Typ, Wert); `None` = nicht übertragen.
    #[serde(default)]
    pub user_attrs: Option<Vec<(String, String, serde_json::Value)>>,
    /// Material-uid je Slot (`None` = leerer Slot).
    pub materials: Vec<Option<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MeshIn {
    pub uid: String,
    /// uids der Meshes, aus denen dieses in Blender kopiert wurde (Umschalt+D): `corner_vid` bezieht sich darauf.
    #[serde(default)]
    pub sources: Vec<String>,
    pub name: String,
    pub file: String,
    pub num_verts: u32,
    pub num_tris: u32,
    /// Namen der UV-Maps in Reihenfolge (`UV0`…).
    pub uv_names: Vec<String>,
    pub has_color: bool,
    pub has_generic: bool,
    /// Vertex-Gruppen: (Name, Bone-uid laut Export oder `None`).
    pub groups: Vec<(String, Option<String>)>,
    pub sections: Vec<Section>,
}

/// Kurve aus Blender. `kind`: `cubic` (NURBS: CVs), `linear` (Poly) oder `bezier` (`points` = Bézierpunkte mit
/// `left`/`right` = Griffen, wird in eine GIANTS-Spline umgerechnet).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CurveIn {
    pub uid: String,
    #[serde(default)]
    pub sources: Vec<String>,
    pub name: String,
    pub kind: String,
    pub closed: bool,
    pub points: Vec<[f32; 3]>,
    #[serde(default)]
    pub left: Vec<[f32; 3]>,
    #[serde(default)]
    pub right: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialIn {
    pub uid: String,
    pub name: String,
    /// Material hat GIANTS-Daten (`ge_shader` gesetzt oder exportiert).
    pub giants: bool,
    pub shader: Option<String>,
    pub variation: Option<String>,
    pub params: Vec<(String, Vec<f64>)>,
    pub textures: Vec<(String, String)>,
    pub custom_maps: Vec<(String, String)>,
    pub attrs: Vec<(String, String)>,
    /// `ge_slot` (`None` = Property fehlt, keine Änderung).
    #[serde(default)]
    pub slot_name: Option<String>,
    /// Grundfarbe (Principled/Viewport) für Materialien ohne GIANTS-Daten.
    pub base_color: [f32; 4],
}

// ---------------------------------------------------------------------------------------------
// Binärpuffer
// ---------------------------------------------------------------------------------------------

/// Baut eine Binärdatei aus Puffern.
#[derive(Default)]
pub struct BinWriter {
    pub bytes: Vec<u8>,
    pub sections: Vec<Section>,
}

impl BinWriter {
    fn push(&mut self, name: &str, dtype: &str, comps: u32, count: usize, data: impl Iterator<Item = [u8; 4]>) {
        let offset = self.bytes.len() as u64;
        for b in data {
            self.bytes.extend_from_slice(&b);
        }
        self.sections.push(Section { name: name.into(), dtype: dtype.into(), comps, count: count as u32, offset });
    }

    pub fn f32s<const N: usize>(&mut self, name: &str, v: &[[f32; N]]) {
        self.push(name, "f32", N as u32, v.len(), v.iter().flatten().map(|x| x.to_le_bytes()));
    }

    pub fn f32_1(&mut self, name: &str, v: &[f32]) {
        self.push(name, "f32", 1, v.len(), v.iter().map(|x| x.to_le_bytes()));
    }

    pub fn i32s<const N: usize>(&mut self, name: &str, v: &[[i32; N]]) {
        self.push(name, "i32", N as u32, v.len(), v.iter().flatten().map(|x| x.to_le_bytes()));
    }

    pub fn i32_1(&mut self, name: &str, v: &[i32]) {
        self.push(name, "i32", 1, v.len(), v.iter().map(|x| x.to_le_bytes()));
    }
}

/// Liest Puffer aus einer Binärdatei.
pub struct BinReader<'a> {
    pub bytes: &'a [u8],
    pub sections: &'a [Section],
}

impl<'a> BinReader<'a> {
    fn raw(&self, name: &str, dtype: &str, comps: u32) -> Result<Option<(&'a [u8], usize)>, BridgeError> {
        let Some(s) = self.sections.iter().find(|s| s.name == name) else { return Ok(None) };
        if s.dtype != dtype || s.comps != comps {
            return Err(BridgeError::Package(format!("Puffer {name}: {} x{} erwartet, {} x{} gefunden", dtype, comps, s.dtype, s.comps)));
        }
        let len = s.count as usize * comps as usize * 4;
        let start = s.offset as usize;
        let data = self
            .bytes
            .get(start..start + len)
            .ok_or_else(|| BridgeError::Package(format!("Puffer {name} reicht über das Dateiende")))?;
        Ok(Some((data, s.count as usize)))
    }

    pub fn f32s<const N: usize>(&self, name: &str) -> Result<Option<Vec<[f32; N]>>, BridgeError> {
        Ok(self.raw(name, "f32", N as u32)?.map(|(d, n)| {
            (0..n).map(|i| std::array::from_fn(|k| f32::from_le_bytes(d[(i * N + k) * 4..(i * N + k) * 4 + 4].try_into().unwrap()))).collect()
        }))
    }

    pub fn f32_1(&self, name: &str) -> Result<Option<Vec<f32>>, BridgeError> {
        Ok(self.raw(name, "f32", 1)?.map(|(d, _)| d.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()))
    }

    pub fn i32_1(&self, name: &str) -> Result<Option<Vec<i32>>, BridgeError> {
        Ok(self.raw(name, "i32", 1)?.map(|(d, _)| d.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()))
    }

    pub fn require<T>(v: Option<T>, name: &str) -> Result<T, BridgeError> {
        v.ok_or_else(|| BridgeError::Package(format!("Puffer {name} fehlt")))
    }
}

pub fn write_json<T: Serialize>(path: &Path, v: &T) -> Result<(), BridgeError> {
    let s = serde_json::to_vec_pretty(v).map_err(|e| BridgeError::Package(e.to_string()))?;
    std::fs::write(path, s).map_err(|e| BridgeError::io(path, e))
}

pub fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, BridgeError> {
    let b = std::fs::read(path).map_err(|e| BridgeError::io(path, e))?;
    serde_json::from_slice(&b).map_err(|e| BridgeError::Package(format!("{}: {e}", path.display())))
}
