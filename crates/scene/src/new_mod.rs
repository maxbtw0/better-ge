//! Neuer Mod aus einem Fahrzeug oder Gebäude des Basegames.
//!
//! ```text
//! FS25_MeinMod/
//!   modDesc.xml  icon.dds  katana.xml  katana.i3d  katana.i3d.shapes
//!   textures/    (nur auf Wunsch, sonst verweist die i3d weiter auf $data)
//! ```
//!
//! Eine Variante (`<parentFile>`) braucht ihre Vorlage: Beide XMLs kommen in den Mod, und die Vorlage zeigt auf die
//! lokale i3d. Alles Übrige (Shader, Sounds, Räder, eingebundene i3ds) bleibt ein Verweis auf `$data`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use i3dxml::{escape, Document, NodeId};
use rayon::prelude::*;

use crate::asset_catalog::{self, file_key};
use crate::paths::{contains, lexical};
use crate::{PathConfig, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

pub const TEXTURE_DIR: &str = "textures";
/// Dieselben DDS-Daten dienen im Icon-Fenster als Hintergrund.
pub const BASE_ICON: &[u8] = include_bytes!("new_mod_icon.dds");
const ICON: (&str, &[u8]) = ("icon.dds", BASE_ICON);
/// Wie beim FS22-Konverter, damit laufen die Mods nachweislich im Spiel.
const DESC_VERSION: u32 = 100;

#[derive(Clone, Debug, Default)]
pub struct NewMod {
    /// XML des Fahrzeugs oder Gebäudes im Basegame.
    pub xml: PathBuf,
    /// Hier hinein kommt der Mod-Ordner.
    pub folder: PathBuf,
    /// Ordnername, zugleich die Kennung des Mods im Spiel.
    pub name: String,
    /// Anzeigename in der Mod-Liste.
    pub title: String,
    pub author: String,
    /// Texturen nach `textures/` kopieren, sonst bleiben sie Verweise auf `$data`.
    pub textures: bool,
}

#[derive(Clone, Debug)]
pub struct Created {
    pub dir: PathBuf,
    /// Die i3d im Mod.
    pub scene: PathBuf,
    /// Anzahl kopierter Texturen.
    pub textures: usize,
    /// Texturen, die schon im Basegame fehlen; ihr Verweis bleibt unverändert.
    pub missing: Vec<String>,
}

/// Das Spiel lädt nur Mods, deren Name aus Buchstaben, Ziffern und `_` besteht und nicht mit einer Ziffer beginnt.
pub fn check_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.is_empty() {
        return Err("Der Mod braucht einen Namen");
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err("Der Mod-Name darf nicht mit einer Ziffer beginnen");
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Im Mod-Namen sind nur Buchstaben ohne Umlaute, Ziffern und _ erlaubt");
    }
    Ok(())
}

/// Vorschlag für den Ordnernamen: `fendt/katana/katana.xml` → `FS25_katana`.
pub fn suggested_name(xml: &Path) -> String {
    let stem = xml.file_stem().unwrap_or_default().to_string_lossy();
    format!("FS25_{}", stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>())
}

fn io(path: &Path, source: std::io::Error) -> SceneError {
    SceneError::Io { path: path.to_path_buf(), source }
}

fn read(path: &Path, xml: bool) -> Result<Document> {
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    let doc = if xml { Document::from_xml_bytes(&bytes) } else { Document::from_bytes(&bytes) };
    doc.map_err(|source| SceneError::Parse { path: path.to_path_buf(), source })
}

fn has_ext(name: &str, list: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

const TEXTURES: &[&str] = &["png", "dds"];
/// Dateien, auf die eine Objekt-XML verweist.
const LINKED: &[&str] = &["png", "dds", "xml", "i3d", "ogg", "wav", "gls"];

struct Plan<'a> {
    paths: &'a PathConfig,
    local_textures: bool,
    /// Quelle ([`file_key`]) → Pfad im Mod.
    targets: HashMap<String, String>,
    /// Vergebene Pfade im Mod, klein geschrieben.
    taken: HashSet<String>,
    copies: Vec<(PathBuf, String)>,
    written: Vec<(String, Vec<u8>)>,
    missing: BTreeSet<String>,
    textures: usize,
}

impl Plan<'_> {
    /// Reserviert einen freien Pfad. Bei gleichem Dateinamen kommt der Quellordner davor: Endungen wie `_normal`
    /// am Schluss bestimmen, wie die Engine eine Textur liest.
    fn reserve(&mut self, dir: &str, source: &Path) -> String {
        let file = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let parent = source.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        let names = [file.clone(), format!("{parent}_{file}")].into_iter().chain((2..).map(|i| format!("{i}_{file}")));
        let target = names.map(|n| format!("{dir}{n}")).find(|n| !self.taken.contains(&n.to_lowercase())).expect("endlos");
        self.taken.insert(target.to_lowercase());
        self.targets.insert(file_key(source), target.clone());
        target
    }

    fn data_ref(&self, file: &Path) -> String {
        self.paths.to_i3d_filename(Path::new(""), file)
    }

    /// Verweis auf eine Textur: kopiert oder weiter `$data`.
    fn texture(&mut self, wanted: &Path) -> String {
        if !self.local_textures {
            return self.data_ref(wanted);
        }
        // Verwiesen wird auf `.png`, ausgeliefert ist meist nur die `.dds`.
        let Some(file) = [wanted.with_extension("dds"), wanted.to_path_buf()].into_iter().find(|p| p.is_file()) else {
            let name = self.data_ref(wanted);
            self.missing.insert(name.clone());
            return name;
        };
        if let Some(target) = self.targets.get(&file_key(&file)) {
            return target.clone();
        }
        let target = self.reserve(&format!("{TEXTURE_DIR}/"), &file);
        self.copies.push((file, target.clone()));
        self.textures += 1;
        target
    }

    fn scene(&mut self, source: &Path) -> Result<String> {
        let mut doc = read(source, false)?;
        let dir = source.parent().unwrap_or(Path::new("")).to_path_buf();
        let target = self.reserve("", source);
        for n in doc.iter().collect::<Vec<_>>() {
            let (attr, companion) = match doc.tag(n) {
                "File" => ("filename", false),
                "Shapes" => ("externalShapesFile", true),
                "Animation" => ("externalAnimFile", true),
                _ => continue,
            };
            let Some(name) = doc.get(n, attr).map(|v| v.into_owned()).filter(|v| !v.is_empty() && !v.starts_with("$dataS")) else { continue };
            let file = lexical(&self.paths.resolve(&dir, &name));
            let link = if companion {
                if !file.is_file() {
                    return Err(SceneError::Invalid(format!("Datei fehlt: {}", file.display())));
                }
                let target = self.reserve("", &file);
                self.copies.push((file, target.clone()));
                target
            } else if has_ext(&name, TEXTURES) {
                self.texture(&file)
            } else {
                self.data_ref(&file)
            };
            if link != name {
                doc.set(n, attr, &link);
            }
        }
        let bytes = doc.to_bytes().map_err(|e| SceneError::Invalid(format!("encoding: {e}")))?;
        self.written.push((target.clone(), bytes));
        Ok(target)
    }

    /// Neuer Wert für einen Verweis in der Objekt-XML, `None` = unverändert.
    fn link(&mut self, value: &str, own: &[PathBuf], scene: &Path, image: bool) -> Option<String> {
        if !has_ext(value, LINKED) {
            return None;
        }
        let file = if value.starts_with("$data/") {
            lexical(&self.paths.resolve(Path::new(""), value))
        } else if value.starts_with('$') {
            return None; // `$dataS/…` und Texte
        } else {
            // Ohne `$` gilt der Pfad im Basegame ab dem Spielordner, im Mod aber ab dem Mod-Ordner.
            let game = self.paths.data_dir.parent().unwrap_or(Path::new(""));
            [game, &self.paths.data_dir].iter().map(|d| lexical(&d.join(value))).find(|p| p.is_file() || p.with_extension("dds").is_file())?
        };
        let link = if file_key(&file) == file_key(scene) {
            self.targets[&file_key(scene)].clone()
        } else if has_ext(value, TEXTURES) && (image || own.iter().any(|d| contains(d, &file))) {
            self.texture(&file)
        } else {
            self.data_ref(&file)
        };
        (link != value).then_some(link)
    }

    fn object(&mut self, source: &Path, mut doc: Document, own: &[PathBuf], scene: &Path) -> Result<()> {
        for n in doc.iter().collect::<Vec<_>>() {
            let tag = doc.tag(n).to_string();
            let attrs: Vec<String> = doc.attrs(n).map(|(k, _)| k.to_string()).collect();
            let set_image = tag == "set" && doc.get(n, "path").is_some_and(|p| p.ends_with("storeData.image"));
            for attr in attrs {
                let value = doc.get(n, &attr).map(|v| v.into_owned()).unwrap_or_default();
                let link = if tag == "parentFile" && attr == "xmlFilename" {
                    let parent = parent_file(&doc, self.paths).and_then(|p| self.targets.get(&file_key(&p)).cloned());
                    parent.filter(|p| *p != value)
                } else {
                    self.link(&value, own, scene, set_image)
                };
                if let Some(link) = link {
                    doc.set(n, &attr, &link);
                }
            }
            if let Some(value) = doc.element_text(n) {
                if let Some(link) = self.link(&value, own, scene, tag == "image") {
                    set_element_text(&mut doc, n, &link);
                }
            }
        }
        let bytes = doc.to_bytes().map_err(|e| SceneError::Invalid(format!("encoding: {e}")))?;
        self.written.push((self.targets[&file_key(source)].clone(), bytes));
        Ok(())
    }
}

fn set_element_text(doc: &mut Document, n: NodeId, value: &str) {
    let texts: Vec<NodeId> = doc.child_nodes(n).iter().copied().filter(|&c| doc.text(c).is_some_and(|t| !t.trim().is_empty() && !t.starts_with("<!--"))).collect();
    if let Some(&first) = texts.first() {
        doc.set_text(first, value);
    }
}

fn parent_file(doc: &Document, paths: &PathConfig) -> Option<PathBuf> {
    let name = doc.get(doc.find(doc.root(), "parentFile")?, "xmlFilename")?;
    let name = name.strip_prefix("$data/").or_else(|| name.strip_prefix("data/")).unwrap_or(&name);
    Some(lexical(&paths.data_dir.join(name)))
}

fn mod_desc(spec: &NewMod, xml: &str) -> String {
    let title = escape(if spec.title.trim().is_empty() { &spec.name } else { spec.title.trim() }).into_owned();
    let author = escape(spec.author.trim()).into_owned();
    format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="no" ?>
<modDesc descVersion="{DESC_VERSION}">
    <author>{author}</author>
    <version>1.0.0.0</version>

    <title>
        <en>{title}</en>
        <de>{title}</de>
    </title>
    <description>
        <en>{title}</en>
        <de>{title}</de>
    </description>

    <iconFilename>{icon}</iconFilename>
    <multiplayer supported="true"/>

    <storeItems>
        <storeItem xmlFilename="{xml}"/>
    </storeItems>
</modDesc>
"#,
        icon = ICON.0,
        xml = escape(xml),
    )
}

/// Legt den Mod in einem neuen Ordner `folder/name` an. Vorhandene Ordner bleiben unangetastet.
pub fn create(spec: &NewMod, paths: &PathConfig) -> Result<Created> {
    let invalid = |text: String| SceneError::Invalid(text);
    check_name(&spec.name).map_err(|e| invalid(e.into()))?;
    if !spec.folder.is_dir() {
        return Err(invalid(format!("Speicherort nicht gefunden: {}", spec.folder.display())));
    }
    let dir = spec.folder.join(&spec.name);
    if paths.is_protected(&dir) {
        return Err(SceneError::ProtectedPath(dir));
    }
    if dir.exists() {
        return Err(invalid(format!("Den Ordner gibt es schon: {}", dir.display())));
    }

    let (plan, scene) = plan(spec, paths)?;
    std::fs::create_dir(&dir).map_err(|e| io(&dir, e))?;
    let write = || -> Result<()> {
        if plan.textures > 0 {
            let textures = dir.join(TEXTURE_DIR);
            std::fs::create_dir(&textures).map_err(|e| io(&textures, e))?;
        }
        plan.copies.par_iter().try_for_each(|(from, to)| std::fs::copy(from, dir.join(to)).map(|_| ()).map_err(|e| io(from, e)))?;
        plan.written.iter().try_for_each(|(to, bytes)| std::fs::write(dir.join(to), bytes).map_err(|e| io(&dir.join(to), e)))
    };
    if let Err(e) = write() {
        // Der Ordner ist in diesem Aufruf entstanden, halb fertig nützt er nichts.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(Created { scene: dir.join(scene), dir, textures: plan.textures, missing: plan.missing.into_iter().collect() })
}

/// Alle Dateien des Mods samt angepasster Verweise, noch ohne etwas zu schreiben. Dazu die i3d im Mod.
fn plan<'a>(spec: &NewMod, paths: &'a PathConfig) -> Result<(Plan<'a>, String)> {
    let invalid = |text: String| SceneError::Invalid(text);
    // Die XML und ihre Vorlagen.
    let mut chain: Vec<(PathBuf, Document)> = Vec::new();
    let mut next = Some(lexical(&spec.xml));
    while let Some(path) = next {
        if chain.iter().any(|(p, _)| file_key(p) == file_key(&path)) {
            return Err(invalid("Die Vorlagen (parentFile) verweisen im Kreis".into()));
        }
        let doc = read(&path, true)?;
        if !matches!(doc.tag(doc.root()), "vehicle" | "placeable") {
            return Err(invalid(format!("Kein Fahrzeug oder Gebäude: {}", path.display())));
        }
        next = parent_file(&doc, paths);
        chain.push((path, doc));
    }
    let scene = asset_catalog::model_file(&chain[0].0, paths)
        .filter(|p| p.is_file())
        .ok_or_else(|| invalid(format!("Keine i3d zu {}", chain[0].0.display())))?;

    let mut plan = Plan {
        paths,
        local_textures: spec.textures,
        targets: HashMap::new(),
        taken: ["moddesc.xml", ICON.0].map(String::from).into(),
        copies: Vec::new(),
        written: Vec::new(),
        missing: BTreeSet::new(),
        textures: 0,
    };
    for (path, _) in &chain {
        plan.reserve("", path);
    }
    let scene_target = plan.scene(&scene)?;
    let own: Vec<PathBuf> = chain.iter().map(|(p, _)| p).chain([&scene]).filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
    let main = plan.targets[&file_key(&chain[0].0)].clone();
    for (path, doc) in chain {
        plan.object(&path, doc, &own, &scene)?;
    }
    plan.written.push(("modDesc.xml".into(), mod_desc(spec, &main).into_bytes()));
    plan.written.push((ICON.0.into(), ICON.1.to_vec()));

    Ok((plan, scene_target))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Temp {
        fn new(tag: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!("new-mod-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("mods")).unwrap();
            let t = Temp(dir);
            t.data("vehicles/a/base/base.xml", r#"<vehicle type="tractor"><storeData><name>Basis</name><image>$data/vehicles/a/base/store_base.png</image></storeData>
<base><filename>$data/vehicles/a/base/base.i3d</filename><sounds filename="$data/vehicles/a/base/sounds/base.xml"/></base><x file="data/shared/lamp.i3d" icon="$data/shared/ui.png" dog="$dataS/character/dog.xml"/></vehicle>"#);
            t.data("vehicles/a/base/base.i3d", r#"<i3D><Files><File fileId="1" filename="$data/vehicles/a/base/base_normal.png"/><File fileId="2" filename="$data/shared/paint/base_normal.png"/>
<File fileId="3" filename="$data/shaders/vehicleShader.xml"/><File fileId="4" filename="fehlt_diffuse.png"/><File fileId="5" filename="$data/shared/lamp.i3d"/></Files>
<Shapes externalShapesFile="base.i3d.shapes"/><Animation externalAnimFile="base.i3d.anim"/><Scene/></i3D>"#);
            for f in ["vehicles/a/base/base_normal.dds", "shared/paint/base_normal.dds", "vehicles/a/base/base.i3d.shapes", "vehicles/a/base/base.i3d.anim", "shared/lamp.i3d", "vehicles/a/base/store_base.dds", "vehicles/b/store_variant.dds", "shared/ui.dds"] {
                t.data(f, f);
            }
            t.data("vehicles/b/variant.xml", r#"<vehicle type="tractor"><parentFile xmlFilename="$data/vehicles/a/base/base.xml"><attributes><set path="vehicle.storeData.name" value="Variante"/>
<set path="vehicle.storeData.image" value="$data/vehicles/b/store_variant.png"/></attributes></parentFile></vehicle>"#);
            t
        }
        fn data(&self, name: &str, text: &str) {
            let path = self.0.join("game/data").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        fn paths(&self) -> PathConfig {
            PathConfig::with_game_dir(self.0.join("game"))
        }
        fn spec(&self, xml: &str, textures: bool) -> NewMod {
            NewMod { xml: self.0.join("game/data").join(xml), folder: self.0.join("mods"), name: "FS25_test".into(), title: "Größe & Co".into(), author: "Max".into(), textures }
        }
    }

    fn text(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn textures_are_copied_on_request() {
        let t = Temp::new("local");
        let made = create(&t.spec("vehicles/a/base/base.xml", true), &t.paths()).unwrap();
        assert_eq!(names(&made.dir), ["base.i3d", "base.i3d.anim", "base.i3d.shapes", "base.xml", "icon.dds", "modDesc.xml", "textures"]);
        assert_eq!(names(&made.dir.join("textures")), ["base_normal.dds", "paint_base_normal.dds", "store_base.dds"]);
        assert_eq!(text(&made.dir, "textures/paint_base_normal.dds"), "shared/paint/base_normal.dds", "gleicher Name, andere Quelle");
        let i3d = text(&made.dir, "base.i3d");
        for want in ["\"textures/base_normal.dds\"", "\"textures/paint_base_normal.dds\"", "\"$data/shaders/vehicleShader.xml\"", "\"$data/shared/lamp.i3d\"", "\"$data/vehicles/a/base/fehlt_diffuse.png\""] {
            assert!(i3d.contains(want), "{want} fehlt in {i3d}");
        }
        assert_eq!(made.missing, ["$data/vehicles/a/base/fehlt_diffuse.png"]);
        assert_eq!(made.textures, 3);
        let xml = text(&made.dir, "base.xml");
        for want in ["<filename>base.i3d</filename>", "<image>textures/store_base.dds</image>", "\"$data/vehicles/a/base/sounds/base.xml\"", "file=\"$data/shared/lamp.i3d\"", "icon=\"$data/shared/ui.png\"", "\"$dataS/character/dog.xml\""] {
            assert!(xml.contains(want), "{want} fehlt in {xml}");
        }
        let desc = text(&made.dir, "modDesc.xml");
        assert!(desc.contains("<de>Größe &amp; Co</de>") && desc.contains("<storeItem xmlFilename=\"base.xml\"/>"));
        Document::from_xml_bytes(desc.as_bytes()).unwrap();
    }

    #[test]
    fn textures_stay_in_the_basegame_otherwise() {
        let t = Temp::new("data");
        let made = create(&t.spec("vehicles/a/base/base.xml", false), &t.paths()).unwrap();
        assert!(!made.dir.join("textures").exists() && made.textures == 0);
        assert!(text(&made.dir, "base.i3d").contains("\"$data/vehicles/a/base/base_normal.png\""));
        assert!(text(&made.dir, "base.xml").contains("<image>$data/vehicles/a/base/store_base.png</image>"));
    }

    #[test]
    fn variants_bring_their_parent_file() {
        let t = Temp::new("variant");
        let made = create(&t.spec("vehicles/b/variant.xml", true), &t.paths()).unwrap();
        let xml = text(&made.dir, "variant.xml");
        assert!(xml.contains("xmlFilename=\"base.xml\"") && xml.contains("\"textures/store_variant.dds\""), "{xml}");
        assert!(text(&made.dir, "base.xml").contains("<filename>base.i3d</filename>"));
        assert!(text(&made.dir, "modDesc.xml").contains("\"variant.xml\""));
        assert!(made.scene.ends_with("base.i3d"));
    }

    #[test]
    fn existing_and_protected_folders_are_refused() {
        let t = Temp::new("refuse");
        let mut spec = t.spec("vehicles/a/base/base.xml", false);
        std::fs::create_dir_all(spec.folder.join("FS25_test")).unwrap();
        assert!(create(&spec, &t.paths()).is_err());
        assert!(names(&spec.folder.join("FS25_test")).is_empty());
        spec.folder = t.0.join("game/data");
        assert!(matches!(create(&spec, &t.paths()), Err(SceneError::ProtectedPath(_))));
        for bad in ["", "25_mod", "FS25 mod", "FS25_Größe", "../x"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    /// Jedes angebotene Fahrzeug und Gebäude, mit und ohne Texturen: alle Verweise führen zu Dateien im Mod oder im
    /// Basegame. Nur geplant, nichts geschrieben.
    #[test]
    #[ignore = "braucht das Basegame"]
    fn basegame_objects_become_complete_mods() {
        let paths = PathConfig::default();
        let list = asset_catalog::basegame(&paths);
        let items: Vec<_> = list.iter().filter(|a| a.kind.is_some()).collect();
        let check = |xml: &Path, textures: bool| -> Vec<String> {
            let spec = NewMod { xml: xml.to_path_buf(), name: "FS25_test".into(), textures, ..Default::default() };
            let (plan, scene) = match plan(&spec, &paths) {
                Ok(p) => p,
                Err(e) => return vec![e.to_string()],
            };
            let files: HashSet<&str> = plan.copies.iter().map(|(_, t)| t.as_str()).chain(plan.written.iter().map(|(t, _)| t.as_str())).collect();
            let mut bad = Vec::new();
            if files.len() != plan.copies.len() + plan.written.len() || !files.contains(scene.as_str()) {
                bad.push("Dateien doppelt oder ohne i3d".into());
            }
            for (name, bytes) in plan.written.iter().filter(|(n, _)| has_ext(n, &["xml", "i3d"])) {
                let doc = if name.ends_with("xml") { Document::from_xml_bytes(bytes) } else { Document::from_bytes(bytes) }.unwrap();
                for n in doc.iter() {
                    let attrs = doc.attrs(n).filter(|(k, _)| !k.starts_with("xsi:")).map(|(k, _)| doc.get(n, k).unwrap().into_owned());
                    for v in attrs.chain(doc.element_text(n)) {
                        let own = v.starts_with("$data/") && has_ext(&v, TEXTURES) && name.ends_with("i3d");
                        if own && textures && !plan.missing.contains(&v) {
                            bad.push(format!("{name}: {v} nicht kopiert"));
                        }
                        if has_ext(&v, &["png", "dds", "xml", "i3d", "shapes", "anim"]) && !v.starts_with('$') && !files.contains(v.as_str()) {
                            bad.push(format!("{name}: {v} fehlt"));
                        }
                    }
                }
            }
            bad
        };
        let found: Vec<String> = items
            .par_iter()
            .flat_map_iter(|a| {
                let xml = a.xml.as_deref().unwrap();
                [true, false].into_iter().flat_map(|t| check(xml, t)).map(|b| format!("{}: {b}", xml.display())).collect::<Vec<_>>()
            })
            .collect();
        println!("{} Objekte, {} auffällig", items.len(), found.len());
        found.iter().for_each(|e| println!("{e}"));
        assert!(items.len() > 900);
        // Verweise, die schon im Basegame ins Leere führen (Kombinationen ohne $data).
        assert!(found.iter().all(|e| e.contains(".xml: vehicles/") || e.contains(".xml: kaweco/") || e.contains(".xml: macDon/")), "unvollständige Mods");
    }
}
