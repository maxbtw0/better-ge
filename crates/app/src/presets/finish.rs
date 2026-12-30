//! Lack, den eine Fahrzeugkonfiguration auf einen Material-Slot legt.
use super::{has_vehicle_shader, inherited, Library, BASE_MAPS, DETAIL_MAPS, LIBRARY, SURFACE};
use scene::{Command, CustomMap, MapDocument, Material, MaterialTexture, SceneError};
use std::collections::BTreeMap;

/// Datei-Ids der Vorlagentexturen in [`Finish::on`]. Sie gelten nur innerhalb des Materials.
const FILES: u32 = u32::MAX - 16;

/// Slotname für alle Materialien eines Bauteils.
pub const ANY_SLOT: &str = "*";

/// Werte und Texturen, die das Material überschreiben. Alles andere behält es.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finish {
    params: BTreeMap<String, String>,
    /// Custom-Map oder Texturplatz → Datei.
    maps: BTreeMap<String, String>,
}

/// (Slot, Material) aller Materialien, ohne Slotnamen der Name des Materials.
pub fn slots(map: &MapDocument) -> Vec<(String, Material)> {
    let mut names = map.material_slot_names();
    map.materials().iter().map(|m| (names.remove(&m.material_id).unwrap_or_else(|| m.name.clone()), m.clone())).collect()
}

fn is_texture(slot: &str) -> bool {
    BASE_MAPS.iter().any(|(s, _)| *s == slot)
}

impl Finish {
    /// Brand Color oder Vorlage. Wie im Spiel gelten ohne Angabe feste Standardwerte statt der Werte des Materials.
    pub fn new(library: &Library, name: &str, color_only: bool) -> Option<Finish> {
        let brand = library.brand(name);
        let template = library.template(name).or_else(|| library.parent_of(brand?));
        if brand.is_none() && template.is_none() {
            return None;
        }
        let mut f = Finish::default();
        f.set("colorScale", inherited(brand, template, "colorScale").unwrap_or("1 1 1"));
        if color_only {
            return Some(f);
        }
        for name in SURFACE {
            let default = if matches!(name, "smoothnessScale" | "metalnessScale") { "1" } else { "0" };
            f.set(name, inherited(brand, template, name).unwrap_or(default));
        }
        for (i, name) in DETAIL_MAPS.into_iter().enumerate() {
            let kind = ["diffuse", "normal", "specular"][i];
            f.set_map(name, template.map_or_else(|| format!("$data/{LIBRARY}/nonMetallic/default_{kind}.png"), |t| t.detail[i].clone()));
        }
        Some(f)
    }

    pub fn set(&mut self, param: &str, value: &str) {
        self.params.insert(param.to_string(), value.to_string());
    }

    pub fn set_map(&mut self, slot: &str, file: String) {
        self.maps.insert(slot.to_string(), file);
    }

    pub fn color(&self) -> Option<&str> {
        self.params.get("colorScale").map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty() && self.maps.is_empty()
    }

    fn merge(&mut self, other: &Finish) {
        self.params.extend(other.params.clone());
        self.maps.extend(other.maps.clone());
    }

    /// Alles, was für einen Slot gilt. Einträge für [`ANY_SLOT`] gelten für jeden. Ohne vehicleShader wirken nur die gewöhnlichen Texturen.
    pub fn of_slot(paints: &[(String, Finish)], slot: &str, vehicle_shader: bool) -> Option<Finish> {
        let mut all = Finish::default();
        paints.iter().filter(|p| p.0 == slot || p.0 == ANY_SLOT).for_each(|p| all.merge(&p.1));
        if !vehicle_shader {
            all.params.clear();
            all.maps.retain(|slot, _| is_texture(slot));
        }
        (!all.is_empty()).then_some(all)
    }

    /// Datei zu einer Id aus [`Self::on`].
    pub fn file(&self, id: u32) -> Option<&str> {
        self.maps.values().nth(id.checked_sub(FILES)? as usize).map(String::as_str)
    }

    /// Kopie des Materials mit diesem Lack, nur für die Anzeige.
    pub fn on(&self, m: &Material) -> Material {
        let mut m = m.clone();
        m.custom_parameters.retain(|(k, _)| !self.params.contains_key(k));
        m.custom_parameters.extend(self.params.clone());
        for (name, file_id) in self.maps.keys().zip(FILES..) {
            let old = match name.as_str() {
                "Texture" => {
                    m.diffuse_color = None;
                    m.diffuse_file.replace(file_id)
                }
                "Normalmap" => m.normal_file.replace(file_id),
                "Glossmap" => m.gloss_file.replace(file_id),
                _ => {
                    let old = m.custom_maps.iter().find(|c| c.name == *name).map(|c| c.file_id);
                    m.custom_maps.retain(|c| c.name != *name);
                    m.custom_maps.push(CustomMap { node: m.node, name: name.clone(), file_id });
                    old
                }
            };
            let slot = if is_texture(name) { name.as_str() } else { "Custommap" };
            match m.textures.iter_mut().find(|t| t.slot == slot && Some(t.file_id) == old) {
                Some(t) => t.file_id = file_id,
                None => m.textures.push(MaterialTexture { node: m.node, slot: slot.to_string(), file_id }),
            }
        }
        m
    }

    /// Schreibt den Lack in das Dokument (Icon-Export auf einer Kopie).
    pub fn apply(&self, map: &mut MapDocument, id: u32) -> Result<(), SceneError> {
        let Some(material) = map.material(id).map(|m| m.node) else { return Ok(()) };
        for (name, value) in &self.params {
            map.execute(Command::SetCustomParameter { material, name: name.clone(), value: Some(value.clone()) })?;
        }
        for (name, file) in &self.maps {
            let (name, filename) = (name.clone(), Some(file.clone()));
            map.execute(if is_texture(&name) { Command::SetMaterialTexture { material, slot: name, filename } } else { Command::SetCustomMap { material, name, filename } })?;
        }
        Ok(())
    }
}

/// Legt die Lacke auf die Materialien ab `first`.
pub fn paint(map: &mut MapDocument, paints: &[(String, Finish)], first: usize) -> Result<(), SceneError> {
    if paints.is_empty() {
        return Ok(());
    }
    for (slot, m) in slots(map).into_iter().skip(first) {
        if let Some(f) = Finish::of_slot(paints, &slot, has_vehicle_shader(map, &m)) {
            f.apply(map, m.material_id)?;
        }
    }
    Ok(())
}
