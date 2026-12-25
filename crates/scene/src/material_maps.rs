//! Texturplätze eines Materials: Zuweisen samt der Farbe, die sie ersetzen, und Autocomplete für Normal und Gloss Map.

use std::collections::HashMap;
use std::path::Path;

use crate::insert::DEFAULT_DIFFUSE_COLOR;
use crate::{Command, MapDocument, Material, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

const NORMAL_TEXTURE: &str = "$data/shared/default_normal.png";
const SPECULAR_TEXTURE: &str = "$data/shared/default_specular.png";
const VMASK_TEXTURE: &str = "$data/shared/default_vmask.png";

/// Von [`MapDocument::complete_maps`] gewählte Textur.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletedMap {
    /// `Normalmap` oder `Glossmap`.
    pub slot: &'static str,
    pub filename: String,
    /// Keine passende Datei gefunden, Standardtextur des Spiels.
    pub fallback: bool,
}

/// Befehle zum Zuweisen/Entfernen einer Textur inkl. der GE-Exklusivität: `diffuseColor` nur ohne Diffuse Map,
/// `specularColor` nur ohne Gloss Map (an allen Basegame-i3ds beobachtet).
pub fn texture_commands(m: &Material, slot: &str, filename: Option<String>) -> Vec<Command> {
    let node = m.node;
    let assign = filename.is_some();
    let mut cmds = vec![Command::SetMaterialTexture { material: node, slot: slot.into(), filename }];
    match (slot, assign) {
        ("Texture", true) if m.diffuse_color.is_some() => {
            cmds.push(Command::SetAttribute { node, name: "diffuseColor".into(), value: None });
        }
        ("Texture", false) if m.diffuse_color.is_none() => {
            cmds.push(Command::SetAttribute { node, name: "diffuseColor".into(), value: Some(DEFAULT_DIFFUSE_COLOR.into()) });
        }
        ("Glossmap", true) if m.specular_color.is_some() => {
            cmds.push(Command::SetAttribute { node, name: "specularColor".into(), value: None });
        }
        ("Glossmap", false) if m.specular_color.is_none() => {
            cmds.push(Command::SetAttribute { node, name: "specularColor".into(), value: Some("0.25 1 0".into()) });
        }
        _ => {}
    }
    cmds
}

/// Dateinamen je Ordner: kleingeschrieben → Schreibweise der Festplatte.
#[derive(Default)]
struct Folders(HashMap<String, HashMap<String, String>>);

impl Folders {
    fn find(&mut self, map: &MapDocument, folder: &str, name: &str) -> Option<String> {
        let names = self.0.entry(folder.to_string()).or_insert_with(|| {
            let files = std::fs::read_dir(map.resolve_path(&format!("{folder}."))).into_iter().flatten().flatten();
            files.filter_map(|f| f.file_name().into_string().ok()).map(|f| (f.to_lowercase(), f)).collect()
        });
        names.get(&name.to_lowercase()).cloned()
    }

    /// Datei zu `folder` + `stem`, geschrieben wie in einer i3d: Zu einer `.png`-Angabe gehört auch eine `.dds`.
    fn texture(&mut self, map: &MapDocument, folder: &str, stem: &str, ext: &str) -> Option<String> {
        if ext.eq_ignore_ascii_case("png") {
            if let Some(found) = self.find(map, folder, &format!("{stem}.dds")) {
                return Some(format!("{folder}{}.{ext}", &found[..found.len() - 4]));
            }
        }
        self.find(map, folder, &format!("{stem}.{ext}")).map(|f| format!("{folder}{f}"))
    }
}

/// (Ordner mit `/`, Name ohne Endung, Endung)
fn split(filename: &str) -> (&str, &str, &str) {
    let at = filename.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (folder, name) = filename.split_at(at);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "dds"));
    (folder, stem, ext)
}

impl MapDocument {
    /// Sucht neben der Diffuse Map nach `<Name>_normal` und `<Name>_specular` (beim Fahrzeug-Shader zuerst `_vmask`),
    /// sonst gelten die Standardtexturen des Spiels. Vorhandene eigene Maps bleiben, außer ihre Datei fehlt. Fehler ohne
    /// Diffuse Map. Ändert nichts, die Zuweisung läuft über [`texture_commands`].
    pub fn complete_maps(&self, material_id: u32) -> Result<Vec<CompletedMap>> {
        let m = self.material(material_id).ok_or_else(|| SceneError::Invalid(format!("Material {material_id} nicht gefunden")))?;
        let name = |id: Option<u32>| id.and_then(|id| self.file(id)).map(|f| f.filename.as_str());
        let diffuse = name(m.diffuse_file).ok_or_else(|| SceneError::Invalid(format!("„{}“ hat keine Diffuse Map", m.name)))?;
        let vehicle = name(m.custom_shader_file).is_some_and(|f| f.to_lowercase().ends_with("vehicleshader.xml"));
        let gloss: &[&str] = if vehicle { &["_vmask", "_specular"] } else { &["_specular"] };
        let slots = [
            ("Normalmap", &["_normal"][..], NORMAL_TEXTURE),
            ("Glossmap", gloss, if vehicle { VMASK_TEXTURE } else { SPECULAR_TEXTURE }),
        ];
        let mut folders = Folders::default();
        let (folder, stem, ext) = split(diffuse);
        let short = stem.len().checked_sub("_diffuse".len()).filter(|&i| stem.is_char_boundary(i) && stem[i..].eq_ignore_ascii_case("_diffuse")).map(|i| &stem[..i]);
        let mut out = Vec::new();
        for (slot, suffixes, default) in slots {
            let current = name(m.slot_file(slot));
            if let Some(c) = current.filter(|c| !is_default(c)) {
                let (folder, stem, ext) = split(c);
                // Das Spiel beachtet Groß- und Kleinschreibung, Windows nicht. In $data stimmt sie.
                if folders.texture(self, folder, stem, ext).is_some_and(|f| f == c || c.starts_with('$')) {
                    continue;
                }
            }
            let mut stems = short.into_iter().chain([stem]).flat_map(|s| suffixes.iter().map(move |x| format!("{s}{x}")));
            let found = stems.find_map(|s| [ext, "dds", "png"].into_iter().find_map(|e| folders.texture(self, folder, &s, e)));
            let fallback = found.is_none();
            let filename = found.unwrap_or_else(|| default.into());
            if current != Some(filename.as_str()) {
                out.push(CompletedMap { slot, filename, fallback });
            }
        }
        Ok(out)
    }
}

fn is_default(filename: &str) -> bool {
    [NORMAL_TEXTURE, SPECULAR_TEXTURE, VMASK_TEXTURE].iter().any(|d| Path::new(d).with_extension("") == Path::new(filename).with_extension(""))
}
