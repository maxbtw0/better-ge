//! Material-Presets: Vorlagen der Detail Library (`materialTemplates.xml`), Brand Colors
//! (`brandMaterialTemplates.xml`) und eigene Presets (`material_presets.ron` neben der Konfiguration).
//! Ein Preset wird zu einem [`Patch`], der sich gegen ein Material vergleichen und anwenden lässt.
//!
//! Werte wie GIANTS: Eine Brand Color erbt Klarlack, Glätte usw. ihrer Vorlage (Fendt Vario 700: `calibratedPaint` +
//! `FENDT_GREY2` = 0.1 / 0.2 / 0.85); Parameter, die weder Vorlage noch Farbe nennen, fehlen im Material.

mod finish;
pub use finish::{paint, slots, Finish, ANY_SLOT};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use scene::math::parse_floats;
use scene::{Command, MapDocument, Material, SceneError};
use serde::{Deserialize, Serialize};

pub const VEHICLE_SHADER: &str = "$data/shaders/vehicleShader.xml";
const LIBRARY: &str = "shared/detailLibrary";
/// Parameter neben `colorScale`, die Vorlagen und Brand Colors setzen.
pub const SURFACE: [&str; 5] = ["smoothnessScale", "metalnessScale", "clearCoatIntensity", "clearCoatSmoothness", "porosity"];
/// Standardtexturen für fehlende Diffuse, Normal und Gloss Map (wie in den Basegame-Fahrzeugen).
pub const BASE_MAPS: [(&str, &str); 3] =
    [("Texture", "$data/shared/white_diffuse.png"), ("Normalmap", "$data/shared/default_normal.png"), ("Glossmap", "$data/shared/default_vmask.png")];
pub const DETAIL_MAPS: [&str; 3] = ["detailDiffuse", "detailNormal", "detailSpecular"];

/// Vorlage der Detail Library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template {
    pub name: String,
    pub category: &'static str,
    pub icon: Option<PathBuf>,
    /// `detailDiffuse`, `detailNormal`, `detailSpecular`.
    pub detail: [String; 3],
    /// `colorScale` und [`SURFACE`], soweit angegeben (Text wie in der XML).
    pub params: Vec<(String, String)>,
}

/// Brand Color.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Brand {
    pub name: String,
    /// Farbname deutsch und Beschreibung.
    pub info: String,
    /// Ausdrücklich genannte Vorlage (sonst gilt der Standard der XML, siehe [`Library::parent_of`]).
    pub parent: Option<String>,
    pub params: Vec<(String, String)>,
    search: String,
}

impl Brand {
    pub fn color(&self) -> [f32; 3] {
        param_color(&self.params).unwrap_or([1.0; 3])
    }
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// `colorScale` (linear) aus einer Parameterliste.
pub fn param_color(params: &[(String, String)]) -> Option<[f32; 3]> {
    let f = parse_floats(param(params, "colorScale")?);
    Some([0, 1, 2].map(|i| f.get(i).copied().unwrap_or(1.0)))
}

/// Wert einer Farbe oder Vorlage: eigene Angabe vor der geerbten.
fn inherited<'a>(brand: Option<&'a Brand>, template: Option<&'a Template>, name: &str) -> Option<&'a str> {
    brand.and_then(|b| param(&b.params, name)).or_else(|| template.and_then(|t| param(&t.params, name)))
}

/// Kategorien in Anzeigereihenfolge, beim Anzeigen mit `i18n::tr` übersetzen.
pub const CATEGORIES: [&str; 14] = [
    i18n::tn!("Paint##noun"), i18n::tn!("Bare metal"), i18n::tn!("Painted metal"), i18n::tn!("Semi-metal"), i18n::tn!("Plastic"), i18n::tn!("Rubber"), i18n::tn!("Wood"), i18n::tn!("Leather"), i18n::tn!("Fabric"), i18n::tn!("Glass"), i18n::tn!("Reflector"), i18n::tn!("Carbon fiber"),
    i18n::tn!("Other"), i18n::tn!("Without template"),
];

fn category(c: &str) -> &'static str {
    match c {
        "calibrated" => i18n::tn!("Paint##noun"),
        "metallic/glass" => i18n::tn!("Glass"),
        "nonMetallic/metal" => i18n::tn!("Painted metal"),
        "mixed/metal" => i18n::tn!("Semi-metal"),
        "nonMetallic/plastic" => i18n::tn!("Plastic"),
        "nonMetallic/rubber" => i18n::tn!("Rubber"),
        "nonMetallic/wood" => i18n::tn!("Wood"),
        "nonMetallic/leather" => i18n::tn!("Leather"),
        "nonMetallic/fabric" => i18n::tn!("Fabric"),
        "nonMetallic/reflector" => i18n::tn!("Reflector"),
        "mixed/carbon" => i18n::tn!("Carbon fiber"),
        c if c.starts_with("metallic/") => i18n::tn!("Bare metal"),
        _ => i18n::tn!("Other"),
    }
}

/// `$l10n_ui_colorGreyDark` → `gray dark`; andere Titel bleiben (ohne doppelte Anführungszeichen).
fn color_title(title: &str) -> String {
    const WORDS: [(&str, &str); 22] = [
        ("black", i18n::tn!("black")),
        ("white", i18n::tn!("white")),
        ("red", i18n::tn!("red")),
        ("green", i18n::tn!("green")),
        ("blue", i18n::tn!("blue")),
        ("yellow", i18n::tn!("yellow")),
        ("orange", "orange"),
        ("grey", i18n::tn!("gray")),
        ("gray", i18n::tn!("gray")),
        ("beige", "beige"),
        ("brown", i18n::tn!("brown")),
        ("silver", i18n::tn!("silver")),
        ("gold", "gold"),
        ("purple", i18n::tn!("purple")),
        ("pink", i18n::tn!("pink")),
        ("dark", i18n::tn!("dark")),
        ("light", i18n::tn!("light")),
        ("matt", "matt"),
        ("olive", i18n::tn!("olive")),
        ("turquoise", i18n::tn!("turquoise")),
        ("navy", i18n::tn!("navy")),
        ("nature", i18n::tn!("natural")),
    ];
    let Some(name) = title.strip_prefix("$l10n_ui_color") else { return title.replace("''", "") };
    let mut words: Vec<String> = Vec::new();
    for c in name.chars() {
        if c.is_uppercase() || words.is_empty() {
            words.push(String::new());
        }
        words.last_mut().expect("Wort").extend(c.to_lowercase());
    }
    words.iter().map(|w| WORDS.iter().find(|(e, _)| e == w).map_or(w.as_str(), |(_, d)| i18n::tr(d))).collect::<Vec<_>>().join(" ")
}

/// Alle Suchwörter müssen vorkommen („fendt grün“).
pub fn matches(text: &str, search: &str) -> bool {
    let text = text.to_lowercase();
    search.to_lowercase().split_whitespace().all(|w| text.contains(w))
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub templates: Vec<Template>,
    pub brands: Vec<Brand>,
    default_parent: String,
    /// Was nicht gelesen werden konnte (Anzeige im Preseter).
    pub problems: Vec<String>,
}

impl Library {
    /// Wie [`Self::load`], je Datenordner nur einmal gelesen (die Config-Preview braucht sie bei jeder Änderung).
    pub fn shared(data_dir: &Path) -> std::sync::Arc<Library> {
        type Cache = std::sync::Mutex<HashMap<PathBuf, std::sync::Arc<Library>>>;
        static CACHE: std::sync::LazyLock<Cache> = std::sync::LazyLock::new(Default::default);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.entry(data_dir.to_path_buf()).or_insert_with(|| std::sync::Arc::new(Library::load(data_dir))).clone()
    }

    pub fn load(data_dir: &Path) -> Library {
        let mut lib = Library::default();
        let read = |rel: &str| {
            let path = data_dir.join(rel);
            std::fs::read(&path).map(|b| assets::shader_xml::decode_text(&b)).map_err(|e| format!("{}: {e}", path.display()))
        };
        match read("shared/detailLibrary/materialTemplates.xml").and_then(|t| parse_templates(&t, data_dir)) {
            Ok(t) => lib.templates = t,
            Err(e) => lib.problems.push(e),
        }
        match read("shared/brandMaterialTemplates.xml").and_then(|t| parse_brands(&t)) {
            Ok((b, parent)) => (lib.brands, lib.default_parent) = (b, parent),
            Err(e) => lib.problems.push(e),
        }
        lib.add_files_without_template(&data_dir.join(LIBRARY));
        lib.templates.sort_by_key(|t| CATEGORIES.iter().position(|c| *c == t.category));
        lib
    }

    /// Texturen der Detail Library, zu denen es keine Vorlage gibt.
    fn add_files_without_template(&mut self, root: &Path) {
        let known: HashSet<String> = self.templates.iter().map(|t| file_key(&t.detail[0])).collect();
        let mut dirs = vec![root.to_path_buf()];
        let mut found = Vec::new();
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = e.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let Some(base) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix("_diffuse.dds")) else { continue };
                let rel = dir.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                let folder = if rel.is_empty() { format!("$data/{LIBRARY}") } else { format!("$data/{LIBRARY}/{rel}") };
                let name = |kind: &str| dir.join(format!("{base}_{kind}.dds")).is_file().then(|| format!("{folder}/{base}_{kind}.png"));
                let Some(diffuse) = name("diffuse").filter(|d| !known.contains(&file_key(d))) else { continue };
                let normal = name("normal").unwrap_or_else(|| format!("$data/{LIBRARY}/flat_normal.png"));
                let specular = name("specular").unwrap_or_else(|| format!("$data/{LIBRARY}/nonMetallic/default_specular.png"));
                found.push(Template { name: base.to_string(), category: i18n::tn!("Without template"), detail: [diffuse, normal, specular], ..Default::default() });
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        self.templates.extend(found);
    }

    pub fn template(&self, name: &str) -> Option<&Template> {
        self.templates.iter().find(|t| t.name == name)
    }

    pub fn brand(&self, name: &str) -> Option<&Brand> {
        self.brands.iter().find(|b| b.name == name)
    }

    /// Vorlage, die GIANTS für eine Farbe benutzt.
    pub fn parent_of(&self, brand: &Brand) -> Option<&Template> {
        self.template(brand.parent.as_deref().unwrap_or(&self.default_parent))
    }

    pub fn find_brands(&self, search: &str) -> Vec<&Brand> {
        self.brands.iter().filter(|b| matches(&b.search, search)).collect()
    }

    /// Erkennt Vorlage und Brand Color an Detail-Texturen und Werten (nur vehicleShader).
    pub fn recognize(&self, map: &MapDocument, m: &Material) -> (Option<&Template>, Option<&Brand>) {
        let cur = Current::of(map, m);
        if !cur.is_vehicle() {
            return (None, None);
        }
        let detail = DETAIL_MAPS.map(|d| cur.maps.get(d).map(|f| file_key(f)));
        let same_files: Vec<&Template> =
            self.templates.iter().filter(|t| t.detail.iter().zip(&detail).all(|(a, b)| b.as_deref() == Some(file_key(a).as_str()))).collect();
        let fits = |n: &str, want: Option<&str>| match (param(&m.custom_parameters, n), want) {
            (Some(a), Some(b)) => same_numbers(a, b),
            (None, None) => true,
            _ => false,
        };
        let surface =
            |t: &Template, b: Option<&Brand>| SURFACE.iter().all(|s| fits(s, b.and_then(|b| param(&b.params, s)).or(param(&t.params, s))));
        if let Some(t) = same_files.iter().find(|t| surface(t, None) && fits("colorScale", param(&t.params, "colorScale"))) {
            return (Some(t), None);
        }
        let by_color: Vec<&Brand> = param(&m.custom_parameters, "colorScale").map_or(Vec::new(), |c| {
            self.brands.iter().filter(|b| param(&b.params, "colorScale").is_some_and(|v| same_numbers(v, c))).collect()
        });
        let brand = by_color.iter().find(|b| m.name.contains(&b.name)).or(by_color.first()).copied();
        let template = same_files
            .iter()
            .find(|t| surface(t, brand))
            .or(same_files.iter().find(|t| param(&t.params, "colorScale").is_none()))
            .or(same_files.first());
        (template.copied(), brand)
    }
}

fn read_params(doc: &i3dxml::Document, e: i3dxml::NodeId) -> Vec<(String, String)> {
    std::iter::once("colorScale").chain(SURFACE).filter_map(|p| doc.get(e, p).map(|v| (p.to_string(), v.trim().to_string()))).collect()
}

fn parse_templates(text: &str, data_dir: &Path) -> Result<Vec<Template>, String> {
    let doc = i3dxml::Document::parse(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for e in doc.iter_tag("template") {
        let get = |n: &str| doc.get(e, n).map(|v| v.into_owned());
        let (Some(name), Some(diffuse), Some(specular)) = (get("name"), get("detailDiffuse"), get("detailSpecular")) else { continue };
        let normal = get("detailNormal").unwrap_or_else(|| format!("$data/{LIBRARY}/flat_normal.png"));
        out.push(Template {
            name,
            category: category(get("category").as_deref().unwrap_or("")),
            icon: get("iconFilename").and_then(|i| i.strip_prefix("$data/").map(|r| data_dir.join(r))),
            detail: [diffuse, normal, specular],
            params: read_params(&doc, e),
        });
    }
    Ok(out)
}

fn parse_brands(text: &str) -> Result<(Vec<Brand>, String), String> {
    let doc = i3dxml::Document::parse(text).map_err(|e| e.to_string())?;
    let parent = doc
        .iter_tag("templates")
        .next()
        .and_then(|r| doc.get(r, "parentTemplateDefault"))
        .map_or_else(|| "calibratedPaint".to_string(), |v| v.into_owned());
    let mut out = Vec::new();
    for e in doc.iter_tag("template") {
        let get = |n: &str| doc.get(e, n).map(|v| v.into_owned());
        let params = read_params(&doc, e);
        let Some(name) = get("name").filter(|_| param(&params, "colorScale").is_some()) else { continue };
        let info = [get("title").map(|t| color_title(&t)), get("description")]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let search = format!("{name} {} {info}", get("brand").unwrap_or_default());
        out.push(Brand { name, info, parent: get("parentTemplate"), params, search });
    }
    out.sort_by_key(|b| b.name.to_lowercase());
    Ok((out, parent))
}

// ------------------------------------------------------------------ Eigene Presets

type Attrs = Vec<(String, String)>;

/// Gespeichertes Material (beliebiger Shader). Dateien stehen als `$data/…` oder absolut darin und werden beim
/// Anwenden auf die geöffnete Datei umgerechnet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnPreset {
    pub name: String,
    pub shader: Option<String>,
    /// Attribute des `<Material>` außer Name, Id und Shader.
    pub attrs: Attrs,
    pub params: Attrs,
    pub maps: Attrs,
    /// Texturplätze: (Slot, Datei, weitere Attribute wie `bumpDepth`).
    pub textures: Vec<(String, String, Attrs)>,
    /// Kinder ohne Datei (z. B. `Reflectionmap`).
    pub extra: Vec<(String, Attrs)>,
}

impl OwnPreset {
    pub fn capture(map: &MapDocument, m: &Material, name: String) -> OwnPreset {
        let file = |id: u32| {
            map.file(id).map(|f| if f.filename.starts_with('$') { f.filename.clone() } else { f.path.to_string_lossy().replace('\\', "/") })
        };
        let own = |n| map.attrs(n).into_iter().filter(|(k, _)| k != "fileId").collect::<Attrs>();
        let doc = map.document();
        OwnPreset {
            name,
            shader: m.custom_shader_file.and_then(file),
            attrs: map.attrs(m.node).into_iter().filter(|(k, _)| !matches!(k.as_str(), "name" | "materialId" | "customShaderId")).collect(),
            params: m.custom_parameters.clone(),
            maps: m.custom_maps.iter().filter_map(|c| Some((c.name.clone(), file(c.file_id)?))).collect(),
            textures: m
                .textures
                .iter()
                .filter(|t| t.slot != "Custommap")
                .filter_map(|t| Some((t.slot.clone(), file(t.file_id)?, own(t.node))))
                .collect(),
            extra: doc
                .children(m.node)
                .filter(|&c| !matches!(doc.tag(c), "CustomParameter" | "Custommap") && doc.get_raw(c, "fileId").is_none())
                .map(|c| (doc.tag(c).to_string(), own(c)))
                .collect(),
        }
    }

    pub fn is_vehicle(&self) -> bool {
        self.shader.as_deref().is_some_and(is_vehicle_file)
    }
}

#[derive(Debug, Default)]
pub struct OwnPresets {
    pub list: Vec<OwnPreset>,
    path: Option<PathBuf>,
}

impl OwnPresets {
    pub fn load(path: Option<PathBuf>) -> OwnPresets {
        let list = match path.as_ref().map(std::fs::read_to_string) {
            Some(Ok(text)) => match ron::from_str(&text) {
                Ok(l) => l,
                Err(e) => {
                    // defekte Datei nicht überschreiben
                    tracing::error!("{}", t!("Own material presets not readable, saving is off: {e}"));
                    return OwnPresets::default();
                }
            },
            _ => Vec::new(),
        };
        OwnPresets { list, path }
    }

    pub fn default_path() -> Option<PathBuf> {
        crate::config::config_path().map(|p| p.with_file_name("material_presets.ron"))
    }

    fn save(&self) -> Result<(), String> {
        let path = self.path.as_ref().ok_or(t!("no storage location"))?;
        let text = ron::ser::to_string_pretty(&self.list, Default::default()).map_err(|e| e.to_string())?;
        scene::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
    }

    fn change(&mut self, f: impl FnOnce(&mut Vec<OwnPreset>)) -> Result<(), String> {
        let before = self.list.clone();
        f(&mut self.list);
        let r = self.save();
        if r.is_err() {
            self.list = before;
        }
        r
    }

    /// Speichert ein Preset; der Name wird bei Bedarf hochgezählt. Liefert den Namen.
    pub fn add(&mut self, mut p: OwnPreset) -> Result<String, String> {
        let base = if p.name.trim().is_empty() { t!("Preset").to_string() } else { p.name.trim().to_string() };
        let mut name = base.clone();
        let mut i = 2;
        while self.list.iter().any(|x| x.name == name) {
            name = format!("{base} {i}");
            i += 1;
        }
        p.name = name.clone();
        self.change(|l| l.push(p))?;
        Ok(name)
    }

    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        self.change(|l| l.retain(|p| p.name != name))
    }

    pub fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() || self.list.iter().any(|p| p.name == new) {
            return Err(t!("Name “{new}” is empty or already taken"));
        }
        self.change(|l| l.iter_mut().filter(|p| p.name == old).for_each(|p| p.name = new.to_string()))
    }
}

// ------------------------------------------------------------------ Patch

pub(crate) fn is_vehicle_file(f: &str) -> bool {
    f.rsplit(['/', '\\']).next().is_some_and(|n| n.eq_ignore_ascii_case("vehicleShader.xml"))
}

/// Dateien ohne Endung und Groß-/Kleinschreibung (`.png`-Verweise laden `.dds`).
fn file_key(f: &str) -> String {
    let f = f.replace('\\', "/").to_lowercase();
    f.strip_suffix(".png").or(f.strip_suffix(".dds")).unwrap_or(&f).to_string()
}

fn same_numbers(a: &str, b: &str) -> bool {
    let (a, b) = (parse_floats(a), parse_floats(b));
    !a.is_empty() && a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 5e-5)
}

fn same_text(a: &str, b: &str) -> bool {
    a == b || same_numbers(a, b)
}

fn same_file(a: &str, b: &str) -> bool {
    file_key(a) == file_key(b)
}

/// Aktueller Stand eines Materials mit Dateinamen statt Ids.
struct Current {
    shader: Option<String>,
    params: HashMap<String, String>,
    maps: HashMap<String, String>,
    textures: HashMap<String, String>,
}

impl Current {
    fn of(map: &MapDocument, m: &Material) -> Current {
        let file = |id: u32| map.file(id).map(|f| f.filename.clone());
        Current {
            shader: m.custom_shader_file.and_then(file),
            params: m.custom_parameters.iter().cloned().collect(),
            maps: m.custom_maps.iter().filter_map(|c| Some((c.name.clone(), file(c.file_id)?))).collect(),
            textures: m.textures.iter().filter(|t| t.slot != "Custommap").filter_map(|t| Some((t.slot.clone(), file(t.file_id)?))).collect(),
        }
    }

    fn is_vehicle(&self) -> bool {
        self.shader.as_deref().is_some_and(is_vehicle_file)
    }
}

/// Hat das Material den vehicleShader (auch als Mod-Kopie)?
pub fn has_vehicle_shader(map: &MapDocument, m: &Material) -> bool {
    m.custom_shader_file.and_then(|f| map.file(f)).is_some_and(|f| is_vehicle_file(&f.filename))
}

/// Was ein Preset übernimmt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts {
    pub detail: bool,
    pub color: bool,
    pub surface: bool,
    /// Vorhandene Diffuse, Normal und Gloss Map ersetzen (sonst nur Lücken füllen).
    pub replace_base: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Parts { detail: true, color: true, surface: true, replace_base: false }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    Template(&'a Template),
    Own(&'a OwnPreset),
    /// Nur die Brand Color.
    ColorOnly,
}

type Values = Vec<(String, Option<String>)>;

/// Gewünschte Werte; `None` entfernt den Eintrag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    /// `Some(None)` entfernt den Shader.
    shader: Option<Option<String>>,
    attrs: Values,
    params: Values,
    maps: Values,
    textures: Vec<(String, String, Attrs)>,
    extra: Vec<(String, Attrs)>,
}

/// Eine sichtbare Änderung (Vorher/Nachher im Preseter).
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

fn set(values: &mut Values, name: &str, value: Option<String>) {
    values.retain(|(k, _)| k != name);
    values.push((name.to_string(), value));
}

impl Patch {
    pub fn new(map: &MapDocument, m: &Material, source: Source, brand: Option<&Brand>, parts: Parts) -> Patch {
        let cur = Current::of(map, m);
        let mut p = Patch::default();
        match source {
            Source::Template(t) => {
                if !cur.is_vehicle() {
                    p.change_shader(&cur, m, Some(VEHICLE_SHADER));
                }
                if parts.detail {
                    for (n, f) in DETAIL_MAPS.iter().zip(&t.detail) {
                        set(&mut p.maps, n, Some(f.clone()));
                    }
                }
                // Vorlage, darüber die Brand Color. Ohne eigene Farbe bleibt die des Materials; nicht genannte
                // Oberflächenwerte entfallen (Standard des Shaders).
                let value = |n: &str| brand.and_then(|b| param(&b.params, n)).or(param(&t.params, n)).map(str::to_string);
                if parts.color {
                    if let Some(c) = value("colorScale") {
                        set(&mut p.params, "colorScale", Some(c));
                    }
                }
                if parts.surface {
                    for s in SURFACE {
                        set(&mut p.params, s, value(s));
                    }
                }
                let base = BASE_MAPS.iter().map(|(s, f)| (s.to_string(), f.to_string(), Vec::new()));
                p.base_maps(m, &cur, base, parts.replace_base);
            }
            Source::Own(o) => p.own(map, m, &cur, o, brand, parts),
            Source::ColorOnly => {
                if let Some(b) = brand.filter(|_| cur.is_vehicle()) {
                    for (n, v) in &b.params {
                        if if n == "colorScale" { parts.color } else { parts.surface } {
                            set(&mut p.params, n, Some(v.clone()));
                        }
                    }
                }
            }
        }
        p
    }

    /// Eigenes Preset: Werte vollständig übernehmen, was es nicht kennt, entfällt. Vorhandene Texturen nur mit
    /// `replace_base` ersetzen.
    fn own(&mut self, map: &MapDocument, m: &Material, cur: &Current, o: &OwnPreset, brand: Option<&Brand>, parts: Parts) {
        match (&o.shader, &cur.shader) {
            (Some(a), Some(b)) if same_file(a, &self.local(map, b)) || same_file(&self.local(map, a), b) => {}
            (None, None) => {}
            (s, _) => self.change_shader(cur, m, s.as_deref()),
        }
        for k in cur.params.keys() {
            set(&mut self.params, k, None);
        }
        for (k, v) in &o.params {
            set(&mut self.params, k, Some(v.clone()));
        }
        for k in cur.maps.keys() {
            set(&mut self.maps, k, None);
        }
        for (k, v) in &o.maps {
            set(&mut self.maps, k, Some(v.clone()));
        }
        // Farbe und Glätte gelten nur ohne Map und bleiben mit ihr weg
        let keep_map = |k: &str| match k {
            "diffuseColor" => m.diffuse_file.is_some() && !parts.replace_base,
            "specularColor" => m.gloss_file.is_some() && !parts.replace_base,
            _ => false,
        };
        for (k, _) in map.attrs(m.node) {
            if !matches!(k.as_str(), "name" | "materialId" | "customShaderId") && !keep_map(&k) {
                set(&mut self.attrs, &k, None);
            }
        }
        for (k, v) in o.attrs.iter().filter(|(k, _)| !keep_map(k)) {
            set(&mut self.attrs, k, Some(v.clone()));
        }
        self.base_maps(m, cur, o.textures.iter().cloned(), parts.replace_base);
        self.extra = o.extra.clone();
        if let Some(b) = brand.filter(|_| o.is_vehicle()) {
            for (n, v) in &b.params {
                set(&mut self.params, n, Some(v.clone()));
            }
        }
    }

    /// Variation, Parameter und Custom-Maps gehören zum bisherigen Shader und entfallen.
    fn change_shader(&mut self, cur: &Current, m: &Material, shader: Option<&str>) {
        self.shader = Some(shader.map(str::to_string));
        if m.custom_shader_variation.is_some() {
            set(&mut self.attrs, "customShaderVariation", None);
        }
        self.params.extend(cur.params.keys().map(|k| (k.clone(), None)));
        self.maps.extend(cur.maps.keys().map(|k| (k.clone(), None)));
    }

    fn base_maps(&mut self, m: &Material, cur: &Current, maps: impl Iterator<Item = (String, String, Attrs)>, replace: bool) {
        for (slot, file, attrs) in maps {
            if cur.textures.contains_key(&slot) && !replace {
                continue;
            }
            // wie `texture_commands`: Farbe und Map schließen sich aus
            match slot.as_str() {
                "Texture" if m.diffuse_color.is_some() => set(&mut self.attrs, "diffuseColor", None),
                "Glossmap" if m.specular_color.is_some() => set(&mut self.attrs, "specularColor", None),
                _ => {}
            }
            self.textures.push((slot, file, attrs));
        }
    }

    /// Änderungen gegenüber dem Material, in Anzeigereihenfolge.
    pub fn changes(&self, map: &MapDocument, m: &Material) -> Vec<Change> {
        let cur = Current::of(map, m);
        let mut out = Vec::new();
        let mut add = |name: &str, old: Option<String>, new: Option<String>, same: fn(&str, &str) -> bool| {
            let equal = match (&old, &new) {
                (Some(a), Some(b)) => same(a, b),
                (None, None) => true,
                _ => false,
            };
            if !equal {
                out.push(Change { name: name.to_string(), old, new });
            }
        };
        if let Some(s) = &self.shader {
            add("Shader", cur.shader.clone(), s.as_deref().map(|s| self.local(map, s)), same_file);
        }
        for (k, v) in &self.attrs {
            add(k, map.attr(m.node, k), v.clone(), same_text);
        }
        for (slot, f, _) in &self.textures {
            let label = match slot.as_str() {
                "Texture" => t!("Diffuse Map"),
                "Normalmap" => t!("Normal Map"),
                "Glossmap" => t!("Gloss Map"),
                "Emissivemap" => t!("Emissive Map"),
                s => s,
            };
            add(label, cur.textures.get(slot).cloned(), Some(self.local(map, f)), same_file);
        }
        for (n, f) in &self.maps {
            add(n, cur.maps.get(n).cloned(), f.as_deref().map(|f| self.local(map, f)), same_file);
        }
        for (n, v) in &self.params {
            add(n, cur.params.get(n).cloned(), v.clone(), same_text);
        }
        for (tag, _) in self.extra.iter().filter(|(tag, _)| map.document().find(m.node, tag).is_none()) {
            add(tag, None, Some(t!("present").into()), same_text);
        }
        out
    }

    /// Absolute Pfade eigener Presets so schreiben, wie die i3d sie speichert.
    fn local(&self, map: &MapDocument, f: &str) -> String {
        if f.starts_with('$') || !Path::new(f).is_absolute() {
            f.to_string()
        } else {
            map.path_config().to_i3d_filename(&map.base_dir(), Path::new(f))
        }
    }

    /// Wendet die Änderungen an; unveränderte Werte behalten ihren Text. Der Aufrufer öffnet die Transaktion.
    pub fn apply(&self, map: &mut MapDocument, material_id: u32) -> Result<(), SceneError> {
        let missing = || SceneError::Invalid(t!("materialId {material_id} missing"));
        let m = map.material(material_id).ok_or_else(missing)?.clone();
        let node = m.node;
        let cur = Current::of(map, &m);
        let mut cmds = Vec::new();
        if let Some(s) = &self.shader {
            let filename = s.as_deref().map(|s| self.local(map, s));
            if filename != cur.shader {
                cmds.push(Command::SetCustomShader { material: node, filename });
            }
        }
        let differs = |old: Option<&String>, new: &Option<String>, same: fn(&str, &str) -> bool| match (old, new) {
            (Some(a), Some(b)) => !same(a, b),
            (None, None) => false,
            _ => true,
        };
        for (k, v) in &self.attrs {
            if differs(map.attr(node, k).as_ref(), v, same_text) {
                cmds.push(Command::SetAttribute { node, name: k.clone(), value: v.clone() });
            }
        }
        for (n, v) in &self.params {
            if differs(cur.params.get(n), v, same_text) {
                cmds.push(Command::SetCustomParameter { material: node, name: n.clone(), value: v.clone() });
            }
        }
        for (n, f) in &self.maps {
            let filename = f.as_deref().map(|f| self.local(map, f));
            if differs(cur.maps.get(n), &filename, same_file) {
                cmds.push(Command::SetCustomMap { material: node, name: n.clone(), filename });
            }
        }
        for (slot, f, _) in &self.textures {
            let filename = Some(self.local(map, f));
            if differs(cur.textures.get(slot), &filename, same_file) {
                cmds.push(Command::SetMaterialTexture { material: node, slot: slot.clone(), filename });
            }
        }
        for (tag, attrs) in self.extra.iter().filter(|(tag, _)| map.document().find(node, tag).is_none()) {
            cmds.push(Command::CreateNode { parent: Some(node), index: None, tag: tag.clone(), attrs: attrs.clone() });
        }
        for c in cmds {
            map.execute(c)?;
        }
        // Attribute der Texturplätze (`bumpDepth`)
        for (slot, _, attrs) in &self.textures {
            let Some(n) = map.material(material_id).ok_or_else(missing)?.slot_node(slot) else { continue };
            for (k, v) in attrs {
                if map.attr(n, k).as_deref() != Some(v) {
                    map.execute(Command::SetAttribute { node: n, name: k.clone(), value: Some(v.clone()) })?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::doc;

    const TEMPLATES: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<templates id="material">
    <template name="calibratedPaint" category="calibrated" iconFilename="$data/shared/detailLibrary/icons/calibratedPaint.png"
        detailDiffuse="$data/shared/detailLibrary/calibrated/calibratedPaint_diffuse.png" detailNormal="$data/shared/detailLibrary/calibrated/calibratedPaint_normal.png"
        detailSpecular="$data/shared/detailLibrary/calibrated/calibratedPaint_specular.png" clearCoatIntensity="0.1000" clearCoatSmoothness="0.2000" smoothnessScale="0.8500"/>
    <template name="rubberBlack" category="nonMetallic/rubber" detailDiffuse="$data/a_diffuse.png" detailNormal="$data/a_normal.png" detailSpecular="$data/a_specular.png" porosity="0.5"/>
</templates>"#;
    const BRANDS: &str = r#"<templates id="brandColor" parentTemplateDefault="calibratedPaint">
    <template name="FENDT_GREY2" brand="FENDT" title="$l10n_ui_colorGreyDark" description="Main Frame color" colorScale="0.0912 0.0914 0.0918"/>
    <template name="FENDT_BLACK2" brand="FENDT" title="$l10n_ui_colorBlack" colorScale="0.0242 0.0263 0.0287" smoothnessScale="0.8000" parentTemplate="rubberBlack"/>
    <template name="ohneFarbe"/>
</templates>"#;

    fn lib() -> Library {
        let (brands, default_parent) = parse_brands(BRANDS).unwrap();
        Library { templates: parse_templates(TEMPLATES, Path::new("D:/data")).unwrap(), brands, default_parent, problems: Vec::new() }
    }

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="tex/own_normal.png"/>
    <File fileId="2" filename="$data/shaders/buildingShader.xml"/>
    <File fileId="3" filename="tex/wood_diffuse.png"/>
  </Files>
  <Materials>
    <Material name="neu" materialId="1" diffuseColor="1 0 0 1" specularColor="0.5 1 0">
      <Normalmap fileId="1" bumpDepth="0.5"/>
    </Material>
    <Material name="wood" materialId="2" customShaderId="2" customShaderVariation="colorScale" alphaBlending="true">
      <CustomParameter name="snowScale" value="0.5"/>
      <Custommap name="mMaskMap" fileId="3"/>
      <Texture fileId="3"/>
      <Normalmap fileId="1" bumpDepth="2"/>
      <Reflectionmap type="planar" refractiveIndex="10"/>
    </Material>
  </Materials>
  <Scene/>
</i3D>"#;

    fn apply(map: &mut MapDocument, id: u32, p: &Patch) {
        map.begin_transaction("Apply preset");
        p.apply(map, id).unwrap();
        map.commit_transaction();
        let m = map.material(id).unwrap().clone();
        assert_eq!(p.changes(map, &m), [], "danach keine Änderungen mehr");
    }

    #[test]
    fn library_parses_categories_colors_and_parents() {
        let l = lib();
        assert_eq!(l.templates[0].category, "Paint##noun");
        assert_eq!(l.templates[0].icon.as_deref(), Some(Path::new("D:/data/shared/detailLibrary/icons/calibratedPaint.png")));
        assert_eq!(l.brands.len(), 2, "ohne colorScale keine Farbe");
        let grey = l.brand("FENDT_GREY2").unwrap();
        assert_eq!(grey.info, "gray dark, Main Frame color");
        assert_eq!(l.parent_of(grey).unwrap().name, "calibratedPaint");
        assert_eq!(l.parent_of(l.brand("FENDT_BLACK2").unwrap()).unwrap().name, "rubberBlack");
        assert_eq!(l.find_brands("fendt gray").len(), 1);
        assert_eq!(l.find_brands("FENDT").len(), 2);
    }

    #[test]
    fn template_fills_gaps_and_keeps_existing_maps() {
        let l = lib();
        let mut map = doc(XML);
        let original = map.document().write();
        let m = map.material(1).unwrap().clone();
        let p = Patch::new(&map, &m, Source::Template(&l.templates[0]), l.brand("FENDT_GREY2"), Parts::default());
        apply(&mut map, 1, &p);
        let m = map.material(1).unwrap().clone();
        let file = |slot: &str| map.file(m.slot_file(slot).unwrap()).unwrap().filename.as_str();
        assert_eq!(file("Texture"), "$data/shared/white_diffuse.png");
        assert_eq!(file("Normalmap"), "tex/own_normal.png", "vorhandene Map bleibt");
        assert_eq!(m.bump_depth, Some(0.5));
        assert_eq!(file("Glossmap"), "$data/shared/default_vmask.png");
        assert_eq!((m.diffuse_color, m.specular_color), (None, None), "Farbe nur ohne Map");
        // wie GIANTS: Klarlack und Glätte der Vorlage bleiben bei einer Brand Color erhalten
        let value = |n: &str| param(&m.custom_parameters, n);
        assert_eq!(value("colorScale"), Some("0.0912 0.0914 0.0918"));
        assert_eq!((value("clearCoatIntensity"), value("clearCoatSmoothness"), value("smoothnessScale")), (Some("0.1000"), Some("0.2000"), Some("0.8500")));
        assert_eq!(value("porosity"), None);
        assert_eq!(l.recognize(&map, &m), (Some(&l.templates[0]), l.brand("FENDT_GREY2")));
        assert!(map.undo());
        assert_eq!(map.document().write(), original, "ein Undo-Schritt");
    }

    #[test]
    fn parts_limit_what_a_template_changes() {
        let l = lib();
        let mut map = doc(XML);
        let m = map.material(1).unwrap().clone();
        let all = Parts { replace_base: true, ..Parts::default() };
        let p = Patch::new(&map, &m, Source::Template(&l.templates[0]), None, all);
        assert!(p.changes(&map, &m).iter().any(|c| c.name == "Normal Map" && c.new.as_deref() == Some("$data/shared/default_normal.png")));
        apply(&mut map, 1, &p);
        // nur Detail-Texturen: Werte der bisherigen Vorlage bleiben
        let m = map.material(1).unwrap().clone();
        let p = Patch::new(&map, &m, Source::Template(&l.templates[1]), None, Parts { color: false, surface: false, ..Parts::default() });
        let names: Vec<String> = p.changes(&map, &m).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["detailDiffuse", "detailNormal", "detailSpecular"]);
        // mit Oberfläche fällt der Klarlack weg, die Farbe des Materials bleibt
        let p = Patch::new(&map, &m, Source::ColorOnly, l.brand("FENDT_GREY2"), Parts::default());
        apply(&mut map, 1, &p);
        let m = map.material(1).unwrap().clone();
        let p = Patch::new(&map, &m, Source::Template(&l.templates[1]), None, Parts::default());
        apply(&mut map, 1, &p);
        let m = map.material(1).unwrap();
        let mut names: Vec<&str> = m.custom_parameters.iter().map(|(n, _)| n.as_str()).collect();
        names.sort();
        assert_eq!(names, ["colorScale", "porosity"]);
    }

    #[test]
    fn color_only_needs_the_vehicle_shader() {
        let l = lib();
        let map = doc(XML);
        let m = map.material(2).unwrap();
        assert_eq!(Patch::new(&map, m, Source::ColorOnly, l.brand("FENDT_GREY2"), Parts::default()), Patch::default());
    }

    #[test]
    fn switching_from_another_shader_drops_its_values() {
        let l = lib();
        let mut map = doc(XML);
        let m = map.material(2).unwrap().clone();
        let p = Patch::new(&map, &m, Source::Template(&l.templates[1]), None, Parts::default());
        apply(&mut map, 2, &p);
        let m = map.material(2).unwrap();
        assert!(has_vehicle_shader(&map, m));
        assert_eq!(m.custom_shader_variation, None);
        assert_eq!(m.custom_parameters, [("porosity".to_string(), "0.5".to_string())]);
        assert!(m.custom_maps.iter().all(|c| c.name.starts_with("detail")));
        assert_eq!(map.file(m.diffuse_file.unwrap()).unwrap().filename, "tex/wood_diffuse.png");
    }

    #[test]
    fn own_preset_copies_a_whole_material() {
        let mut map = doc(XML);
        let wood = map.material(2).unwrap().clone();
        let preset = OwnPreset::capture(&map, &wood, "Wood".into());
        assert_eq!(preset.shader.as_deref(), Some("$data/shaders/buildingShader.xml"));
        assert_eq!(preset.extra.len(), 1);
        let m = map.material(1).unwrap().clone();
        let p = Patch::new(&map, &m, Source::Own(&preset), None, Parts { replace_base: true, ..Parts::default() });
        apply(&mut map, 1, &p);
        assert_eq!(map.material_signature(1), map.material_signature(2), "gleiche Eigenschaften");
        assert_eq!(map.material(1).unwrap().name, "neu", "Name bleibt");
        // ohne Ersetzen bleiben vorhandene Maps
        assert!(map.undo());
        let p = Patch::new(&map, &m, Source::Own(&preset), None, Parts::default());
        apply(&mut map, 1, &p);
        assert_eq!(map.material(1).unwrap().bump_depth, Some(0.5));
        assert_eq!(map.material(1).unwrap().diffuse_color, None);
    }

    #[test]
    fn own_presets_are_stored_and_names_stay_unique() {
        let dir = std::env::temp_dir().join(format!("betterge-presets-{}", std::process::id()));
        let path = dir.join("material_presets.ron");
        let mut own = OwnPresets::load(Some(path.clone()));
        let p = OwnPreset { name: "Wood".into(), params: vec![("a".into(), "1".into())], ..Default::default() };
        assert_eq!(own.add(p.clone()).unwrap(), "Wood");
        assert_eq!(own.add(p).unwrap(), "Wood 2");
        assert!(own.rename("Wood 2", "Wood").is_err());
        own.rename("Wood 2", "Pine").unwrap();
        own.remove("Wood").unwrap();
        let back = OwnPresets::load(Some(path.clone()));
        assert_eq!(back.list, own.list);
        assert_eq!(back.list[0].name, "Pine");
        // defekte Datei wird nicht überschrieben
        std::fs::write(&path, "kaputt").unwrap();
        assert!(OwnPresets::load(Some(path.clone())).add(OwnPreset::default()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "kaputt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "braucht das Basegame"]
    fn basegame_library_and_vario_presets() {
        let paths = scene::PathConfig::default();
        let l = Library::load(&paths.data_dir);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert!(l.templates.len() >= 105 && l.brands.len() > 1100);
        assert!(l.brands.iter().all(|b| l.parent_of(b).is_some()), "jede Farbe hat eine Vorlage");
        let vario = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/T11_blender_material/vario700.i3d");
        let map = MapDocument::open(vario).unwrap();
        let of = |name: &str| {
            let m = map.materials().iter().find(|m| m.name == name).unwrap();
            let (t, b) = l.recognize(&map, m);
            (t.map(|t| t.name.as_str()), b.map(|b| b.name.as_str()))
        };
        assert_eq!(of("vario700_FENDT_GREY2_mat"), (Some("calibratedPaint"), Some("FENDT_GREY2")));
        assert_eq!(of("vario700_mainChassis_mat"), (Some("calibratedGlossPaint"), Some("FENDT_NEWGREEN1")));
        assert_eq!(of("vario700_rubberBlack_mat"), (Some("rubberBlack"), None));
        assert_eq!(of("vario700Interior_leather1_FENDT_BLACK1_mat"), (Some("leather1"), Some("FENDT_BLACK1")));
        assert_eq!(of("vario700_plasticGraniteGrainSmallBlack_mat"), (Some("plasticGraniteGrainSmallBlack"), None));
        // dieselbe Vorlage noch einmal anwenden ändert nichts an einem GIANTS-Material
        let m = map.materials().iter().find(|m| m.name == "vario700_FENDT_GREY2_mat").unwrap();
        let p = Patch::new(&map, m, Source::Template(l.template("calibratedPaint").unwrap()), l.brand("FENDT_GREY2"), Parts::default());
        assert_eq!(p.changes(&map, m), []);
    }
}
