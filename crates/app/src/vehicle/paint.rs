//! Lack aus der Fahrzeug-XML: `<material>` der gewählten Varianten, Farbgruppen, Felgen und Naben.
use super::Config;
use crate::presets::{Finish, Library, DETAIL_MAPS};
use crate::references::Paints;
use i3dxml::Document;
use scene::math::parse_floats;
use scene::{NodeId, PathConfig};
use std::path::{Path, PathBuf};

pub struct Painter<'a> {
    config: &'a Config,
    xml: &'a Document,
    library: Library,
    paths: &'a PathConfig,
    /// Mod-Ordner des Fahrzeugs, ohne `modDesc.xml` der Ordner seiner XML.
    root: PathBuf,
}

fn flag(xml: &Document, n: NodeId, key: &str) -> bool {
    matches!(xml.get_raw(n, key), Some("true" | "1"))
}

impl<'a> Painter<'a> {
    pub fn new(config: &'a Config, paths: &'a PathConfig, path: &'a Path) -> Self {
        let root = scene::paths::mod_root(path).or_else(|| path.parent().map(Path::to_path_buf)).unwrap_or_default();
        Self { config, xml: &config.xml, library: Library::load(&paths.data_dir), paths, root }
    }

    pub fn paths(&self) -> &PathConfig {
        self.paths
    }

    /// Datei `name` aus der Fahrzeug-XML oder einer von ihr genannten XML `from`. Das Spiel sucht alle ab dem
    /// Mod-Ordner; nur wenn dort nichts liegt, gilt der Ordner von `from`.
    pub fn file(&self, from: &Path, name: &str) -> PathBuf {
        let file = self.paths.resolve(&self.root, name);
        if file.exists() {
            return file;
        }
        let beside = self.paths.resolve(from.parent().unwrap_or(Path::new("")), name);
        if beside.exists() { beside } else { file }
    }

    /// Farbe aus einem Vorlagennamen oder drei Zahlen.
    fn color(&self, value: &str) -> Option<String> {
        let named = Finish::new(&self.library, value, true).and_then(|f| f.color().map(str::to_owned));
        named.or_else(|| (parse_floats(value).len() == 3).then(|| value.trim().to_owned()))
    }

    /// `VehicleMaterial` an `n`. `base`: Lack der gewählten Farbe, gilt ohne eigene Vorlage.
    pub fn material(&self, xml: &Document, n: NodeId, base: Option<&Finish>) -> Finish {
        let color_only = flag(xml, n, "materialTemplateUseColorOnly");
        let mut f = match (xml.get_raw(n, "materialTemplateName"), base) {
            (Some(name), _) => Finish::new(&self.library, name, color_only).unwrap_or_default(),
            (None, Some(base)) => {
                let mut f = if color_only { Finish::default() } else { base.clone() };
                if let Some(color) = base.color() {
                    f.set("colorScale", &self.contrast(xml, n, color).unwrap_or_else(|| color.to_owned()));
                }
                f
            }
            (None, None) => Finish::default(),
        };
        if let Some(color) = xml.get_raw(n, "materialTemplateNameColor").and_then(|s| self.color(s)) {
            f.set("colorScale", &color);
        }
        let child = |tag, key| xml.find(n, tag).and_then(|c| xml.get_raw(c, key));
        if let Some(color) = child("colorScale", "value").and_then(|s| self.color(s)) {
            f.set("colorScale", &color);
        }
        for (param, tag, key) in [
            ("smoothnessScale", "smoothness", "value"),
            ("metalnessScale", "metalness", "value"),
            ("clearCoatSmoothness", "clearCoat", "smoothness"),
            ("clearCoatIntensity", "clearCoat", "intensity"),
        ] {
            if let Some(v) = child(tag, key) {
                f.set(param, v);
            }
        }
        for (tag, slots) in [("detail", DETAIL_MAPS), ("textures", ["Texture", "Normalmap", "Glossmap"])] {
            for (slot, key) in slots.into_iter().zip(["diffuse", "normal", "specular"]) {
                if let Some(file) = child(tag, key) {
                    let local = || self.paths.resolve(&self.root, file).to_string_lossy().into_owned();
                    f.set_map(slot, if file.starts_with('$') { file.to_owned() } else { local() });
                }
            }
        }
        f
    }

    /// Schrift auf heller Farbe dunkel und umgekehrt.
    fn contrast(&self, xml: &Document, n: NodeId, color: &str) -> Option<String> {
        if !flag(xml, n, "useContrastColor") {
            return None;
        }
        let brightness: f32 = parse_floats(color).iter().zip([0.2126, 0.7152, 0.0722]).map(|(c, w)| c * w).sum();
        let threshold = xml.get_raw(n, "contrastThreshold").and_then(|s| s.parse().ok()).unwrap_or(0.5);
        let (key, default) = if brightness > threshold { ("contrastColorDark", "0 0 0") } else { ("contrastColorBright", "0.9 0.9 0.9") };
        xml.get_raw(n, key).and_then(|s| self.color(s)).or_else(|| Some(default.to_owned()))
    }

    /// Lack der gewählten Variante einer Farbgruppe.
    fn chosen_color(&self, tag: &str) -> Option<Finish> {
        let n = self.config.selected(tag)?;
        let group = self.xml.parent(n)?;
        let template = self.xml.get_raw(n, "materialTemplateName").or_else(|| {
            flag(self.xml, group, "useDefaultColors").then(|| self.xml.get_raw(group, "defaultColorMaterialTemplateName").unwrap_or("calibratedPaint"))
        });
        let mut f = template.and_then(|name| Finish::new(&self.library, name, false)).unwrap_or_default();
        match self.xml.get_raw(n, "color").and_then(|s| self.color(s)) {
            Some(color) => f.set("colorScale", &color),
            None if f.color().is_none() => f.set("colorScale", "1 1 1"),
            None => {}
        }
        Some(f)
    }

    /// `<material materialSlotName>` der gewählten Varianten und der Farbgruppen.
    pub fn configured(&self) -> Paints {
        let xml = self.xml;
        let mut out = Vec::new();
        for n in xml.iter_tag("material").filter(|&n| self.config.active(n)) {
            let Some(slot) = xml.get_raw(n, "materialSlotName") else { continue };
            // Räder und Naben lackieren nur sich selbst, siehe `hub` und `wheels::parts`
            let above = std::iter::successors(xml.parent(n), |&p| xml.parent(p));
            if above.into_iter().any(|p| matches!(xml.tag(p), "wheel" | "hub")) {
                continue;
            }
            let base = xml.parent(n).and_then(|p| xml.tag(p).strip_suffix("s")).filter(|t| t.ends_with("Configuration")).and_then(|t| self.chosen_color(t));
            out.push((slot.to_owned(), self.material(xml, n, base.as_ref())));
        }
        out
    }

    /// Felge oder Nabe: eigene Vorlage, sonst die Farbe einer Gruppe.
    fn wheel_material(&self, el: Option<NodeId>, hub: bool, rim: Option<&Finish>) -> Option<Finish> {
        let own = el.map(|n| self.material(self.xml, n, None)).filter(|f| !f.is_empty());
        let set = |key| el.is_some_and(|n| flag(self.xml, n, key));
        if set("useBaseColor") {
            return self.chosen_color("baseColorConfiguration").or(own);
        }
        if let Some(i) = el.and_then(|n| self.xml.get_raw(n, "useDesignColorIndex")) {
            let tag = if matches!(i, "0" | "1") { "designColorConfiguration".to_owned() } else { format!("designColor{i}Configuration") };
            return self.chosen_color(&tag).or(own);
        }
        if (own.is_none() && !hub) || set("useRimColor") {
            return self.chosen_color("rimColorConfiguration").or_else(|| rim.cloned()).or(own).or_else(|| Finish::new(&self.library, "RIM_DEFAULT", false));
        }
        own
    }

    fn rim(&self, wheels: NodeId) -> Option<Finish> {
        self.wheel_material(self.xml.find(wheels, "rimMaterial"), false, None)
    }

    /// Fahrzeugweiter Lack der Felgen und Naben.
    pub fn wheels(&self) -> Paints {
        let Some(wheels) = self.xml.find(self.xml.root(), "wheels") else { return Vec::new() };
        let rim = self.rim(wheels);
        let mut out: Paints = ["rim_inner_mat", "rim_outer_mat"].into_iter().filter_map(|s| Some((s.to_owned(), rim.clone()?))).collect();
        for (tag, slot, hub) in [
            ("innerRimMaterial", "rim_inner_mat", false),
            ("outerRimMaterial", "rim_outer_mat", false),
            ("additionalMaterial", "rim_additional_mat", false),
            ("hubMaterial", "hub_main_mat", true),
            ("hubBoltMaterial", "hub_bolt_mat", true),
        ] {
            if let Some(f) = self.wheel_material(self.xml.find(wheels, tag), hub, rim.as_ref()) {
                out.push((slot.to_owned(), f));
            }
        }
        out
    }

    /// Eigener Lack eines `<hub>`.
    pub fn hub(&self, n: NodeId) -> Paints {
        let rim = self.xml.find(self.xml.root(), "wheels").and_then(|w| self.rim(w));
        [
            ("material", "hub_main_mat"),
            ("boltMaterial", "hub_bolt_mat"),
            ("additionalMaterial", "hub_main_additional_mat"),
            ("boltAdditionalMaterial", "hub_bolt_additional_mat"),
        ]
        .into_iter()
        .filter_map(|(tag, slot)| Some((slot.to_owned(), self.wheel_material(Some(self.xml.find(n, tag)?), true, rim.as_ref())?)))
        .collect()
    }

    /// Vorlage `name` für beide Felgenhälften (`rimMaterialTemplateName` eines Rads).
    pub fn rims(&self, name: &str) -> Paints {
        let f = Finish::new(&self.library, name, false);
        ["rim_inner_mat", "rim_outer_mat"].into_iter().filter_map(|s| Some((s.to_owned(), f.clone()?))).collect()
    }
}
