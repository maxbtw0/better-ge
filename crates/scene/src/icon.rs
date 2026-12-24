//! Shop-Bild und Mod-Icon: Einstellungen, Zielpfade aus den XMLs des Mods und Schreiben der Dateien. Gezeichnet wird im
//! Renderer (`render::icon`), Dateiformat: `docs/format/icons.md`.

use std::path::{Path, PathBuf};

use i3dxml::Document;
use serde::{Deserialize, Serialize};

use crate::paths::{lexical, mod_root, same_file};
use crate::{MapDocument, NodeId, PathConfig, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Erlaubte Kantenlängen beim Rendern und in der Ausgabe.
pub const SIZES: [u32; 5] = [256, 512, 1024, 2048, 4096];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IconKind {
    /// Bild im Shop (`<storeData><image>`).
    #[default]
    Store,
    /// Symbol des Mods in der Modauswahl (`<iconFilename>`).
    Mod,
}

impl IconKind {
    pub const ALL: [IconKind; 2] = [IconKind::Store, IconKind::Mod];

    pub fn label(self) -> &'static str {
        match self {
            IconKind::Store => "Shop-Bild",
            IconKind::Mod => "Mod-Icon",
        }
    }
}

/// Was hinter dem Objekt liegt.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Backdrop {
    /// Originaler Hintergrund aus „Neuer Mod aus Spielinhalt“.
    BaseMod,
    #[default]
    Transparent,
    /// Farbe (sRGB), zur Mitte hin etwas heller.
    Color([u8; 3]),
    /// Bild des Nutzers (PNG oder DDS), auf das Icon gestreckt.
    Image(PathBuf),
}

/// Einstellungen eines Icons. Kamerawinkel wie im GIANTS Icon Generator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconOptions {
    /// Drehung um die Hochachse (Grad), `CAMERA_Y_ROT` des GIANTS-Tools.
    pub camera_y: f32,
    /// Neigung (Grad, negativ = von oben), `CAMERA_X_ROT`.
    pub camera_x: f32,
    /// Öffnungswinkel (Grad).
    pub fov: f32,
    pub light: f32,
    /// Licht von rechts (Grad, relativ zur Kamera) und Höhe über dem Horizont.
    pub light_side: f32,
    pub light_height: f32,
    pub shadows: bool,
    /// Deckkraft des Bodenschattens (%).
    pub shadow_strength: f32,
    /// In der Höhe zentrieren; sonst unten bündig.
    pub center: bool,
    /// Boden unter den tiefsten sichtbaren Punkt legen statt auf die Höhe des Ursprungs.
    pub auto_height: bool,
    /// Freier Rand (% der Bildbreite).
    pub margin: f32,
    /// Verschiebung (% der Bildbreite) nach rechts und oben.
    pub offset: [f32; 2],
    pub render_size: u32,
    pub size: u32,
    pub dds: bool,
    pub png: bool,
    pub caption: String,
    pub grid: bool,
    pub backdrop: Backdrop,
}

impl Default for IconOptions {
    fn default() -> Self {
        IconOptions::preset(IconKind::Store)
    }
}

impl IconOptions {
    /// Vorgaben. Kamera, Größen, Schatten und Zentrierung wie in den Einstellungen des GIANTS-Tools; Licht,
    /// Öffnungswinkel und Rand an Shop-Bildern des Basegames gemessen.
    pub fn preset(kind: IconKind) -> IconOptions {
        IconOptions {
            camera_y: -226.0,
            camera_x: -4.0,
            fov: 30.0,
            light: 1.2,
            light_side: 22.0,
            light_height: 35.0,
            shadows: true,
            shadow_strength: 20.0,
            center: kind == IconKind::Mod,
            auto_height: false,
            margin: 7.0,
            offset: [0.0; 2],
            render_size: 2048,
            size: 512,
            dds: true,
            png: false,
            caption: String::new(),
            grid: false,
            backdrop: match kind {
                IconKind::Store => Backdrop::Transparent,
                IconKind::Mod => Backdrop::BaseMod,
            },
        }
    }

    /// Winkel der Kamera um die Hochachse (Grad), 0 = genau von vorn (+Z).
    pub fn yaw(&self) -> f32 {
        -180.0 - self.camera_y
    }

    /// Werte in den zulässigen Bereich bringen (Python, bearbeitete Einstellungsdatei).
    pub fn sanitized(mut self) -> IconOptions {
        let fix = |v: &mut f32, lo: f32, hi: f32, default: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { default };
        let d = IconOptions::default();
        fix(&mut self.camera_y, -360.0, 360.0, d.camera_y);
        fix(&mut self.camera_x, -89.0, 89.0, d.camera_x);
        fix(&mut self.fov, 2.0, 100.0, d.fov);
        fix(&mut self.light, 0.0, 10.0, d.light);
        fix(&mut self.light_side, -180.0, 180.0, d.light_side);
        fix(&mut self.light_height, 5.0, 90.0, d.light_height);
        fix(&mut self.shadow_strength, 0.0, 100.0, d.shadow_strength);
        fix(&mut self.margin, 0.0, 45.0, d.margin);
        self.offset.iter_mut().for_each(|v| fix(v, -100.0, 100.0, 0.0));
        self.size = self.size.clamp(32, 4096).next_multiple_of(4);
        self.render_size = self.render_size.clamp(256, 4096).max(self.size);
        self
    }
}

/// Datei, die eine XML des Mods als Icon nennt.
#[derive(Clone, Debug, PartialEq)]
pub struct IconFile {
    pub source: PathBuf,
    pub kind: IconKind,
    /// Zieldatei; bei `.png` in der XML die `.dds`, die das Spiel stattdessen liest.
    pub path: PathBuf,
    /// XML, in der sie steht.
    pub xml: PathBuf,
}

/// Wo die Icons zur i3d `scene` hingehören: Shop-XMLs im Mod, die genau diese i3d verkaufen, danach das Mod-Icon.
/// Ohne Mod gilt der Ordner der i3d. Liest alle XMLs des Ordners, bei großen Mods im Hintergrund aufrufen.
pub fn icon_files(scene: &Path, paths: &PathConfig) -> Vec<IconFile> {
    project_icons(scene, paths).into_iter().filter(|f| f.kind == IconKind::Mod || same_file(&f.source, scene)).collect()
}

/// Auch die anderen Shop-Motive des Projekts für den Stapel.
pub fn project_icons(scene: &Path, paths: &PathConfig) -> Vec<IconFile> {
    let Some(dir) = crate::asset_catalog::project_dir(scene) else { return Vec::new() };
    let mut out: Vec<IconFile> = Vec::new();
    for a in crate::asset_catalog::folder(&dir, paths, None) {
        let (Some(image), Some(xml)) = (a.image, a.xml) else { continue };
        let path = on_disk(&image);
        if crate::paths::contains(&dir, &path)
            && (!crate::paths::contains(&paths.data_dir, &path) || crate::paths::contains(&paths.data_dir, scene))
            && !out.iter().any(|f| f.path == path && f.source == a.file)
        {
            out.push(IconFile { source: a.file, kind: IconKind::Store, path, xml });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.extend(mod_root(scene).and_then(|root| mod_icon(&root)));
    out
}

/// `<iconFilename>` der `modDesc.xml`.
fn mod_icon(root: &Path) -> Option<IconFile> {
    let xml = root.join("modDesc.xml");
    let doc = Document::from_xml_bytes(&std::fs::read(&xml).ok()?).ok()?;
    let name = doc.find(doc.root(), "iconFilename").and_then(|n| doc.element_text(n))?;
    let name = name.trim();
    (!name.is_empty() && !name.starts_with('$')).then(|| IconFile {
        source: root.to_owned(),
        kind: IconKind::Mod,
        path: on_disk(&lexical(&root.join(name))),
        xml,
    })
}

/// XMLs nennen oft `.png`, geladen wird die `.dds` daneben.
fn on_disk(path: &Path) -> PathBuf {
    path.with_extension("dds")
}

/// Vorschlag, wenn keine XML ein Ziel nennt: neben der i3d wie im Basegame.
pub fn suggested_file(scene: Option<&Path>, kind: IconKind) -> PathBuf {
    let stem = scene.and_then(Path::file_stem).map_or("objekt".into(), |s| s.to_string_lossy().into_owned());
    let name = match kind {
        IconKind::Store => format!("store_{stem}.dds"),
        IconKind::Mod => format!("icon_{stem}.dds"),
    };
    scene.map_or_else(|| PathBuf::from(&name), |s| s.with_file_name(&name))
}

/// Darf `path` geschrieben werden? Basegame nie, vorhandene Dateien nur mit `overwrite`.
pub fn check_target(path: &Path, paths: &PathConfig, overwrite: bool) -> Result<()> {
    if paths.is_protected(path) {
        return Err(SceneError::ProtectedPath(path.to_path_buf()));
    }
    if path.is_dir() {
        return Err(SceneError::Invalid(format!("{} ist ein Ordner", path.display())));
    }
    if !overwrite && path.exists() {
        return Err(SceneError::Invalid(format!("{} gibt es schon", path.display())));
    }
    Ok(())
}

/// Schreibt alle Dateien eines Icons. Erst prüfen, dann schreiben: Scheitert die Prüfung, bleibt alles, wie es war.
pub fn write_files(files: &[(PathBuf, Vec<u8>)], paths: &PathConfig, overwrite: bool) -> Result<()> {
    for (path, _) in files {
        check_target(path, paths, overwrite)?;
    }
    files.iter().try_for_each(|(path, bytes)| crate::document::write_atomic(path, bytes))
}

/// Auftrag aus einem Skript (`ge.renderIcon`), den der Editor nach dem Skript ausführt.
#[derive(Clone, Debug, PartialEq)]
pub struct IconJob {
    pub path: PathBuf,
    /// Nodes samt Kindern, leer = ganze i3d.
    pub nodes: Vec<NodeId>,
    pub options: IconOptions,
    pub overwrite: bool,
}

impl IconJob {
    /// Zu schreibende Dateien `(Pfad, DDS)` nach den gewählten Formaten.
    pub fn outputs(path: &Path, options: &IconOptions) -> Vec<(PathBuf, bool)> {
        let dds = options.dds.then(|| (path.with_extension("dds"), true));
        let png = options.png.then(|| (path.with_extension("png"), false));
        dds.into_iter().chain(png).collect()
    }
}

impl MapDocument {
    /// Höhe des Bodens und Drehung (rad) des Motivs: bei der ganzen i3d ihr Ursprung, sonst der des ersten Nodes. Auf
    /// einer Map dreht sich die Kamera mit dem Objekt, damit es wie im Shop von vorn erscheint.
    pub fn icon_base(&self, nodes: &[NodeId]) -> (f32, f32) {
        let Some(world) = nodes.first().and_then(|&n| self.world_matrix(n)) else { return (0.0, 0.0) };
        let front = world.transform_vector3(glam::Vec3::Z);
        let turn = if self.terrain_node().is_some() && front.length() > 1e-4 { front.x.atan2(front.z) } else { 0.0 };
        (world.w_axis.y, turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bettereditor-icon-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn targets_come_from_the_shop_xml_and_mod_desc() {
        let dir = temp("targets");
        let i3d = dir.join("vehicles/plow/plow.i3d");
        write(&i3d, "<i3D/>");
        write(&dir.join("vehicles/other.i3d"), "<i3D/>");
        write(&dir.join("modDesc.xml"), "<modDesc><iconFilename>icon_plow.png</iconFilename></modDesc>");
        let xml = |file: &str, image: &str| {
            format!("<vehicle><storeData><name>a</name><image>{image}</image></storeData><base><filename>{file}</filename></base></vehicle>")
        };
        write(&dir.join("plow.xml"), &xml("vehicles/plow/plow.i3d", "icons/store_plow.png"));
        write(&dir.join("plow2.xml"), &xml("vehicles/plow/plow.i3d", "icons/store_plow2.dds"));
        write(&dir.join("empty.xml"), &xml("vehicles/plow/plow.i3d", "$data/store/store_empty.png"));
        write(&dir.join("other.xml"), &xml("vehicles/other.i3d", "store_other.dds"));
        let paths = PathConfig::default();
        assert_eq!(project_icons(&i3d, &paths).len(), 4);
        let found = icon_files(&i3d, &paths);
        let short: Vec<_> = found.iter().map(|f| (f.kind, f.path.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"))).collect();
        assert_eq!(
            short,
            [(IconKind::Store, "icons/store_plow.dds".into()), (IconKind::Store, "icons/store_plow2.dds".into()), (IconKind::Mod, "icon_plow.dds".into())]
        );
        assert!(found[0].xml.ends_with("plow.xml"));
        assert_eq!(suggested_file(Some(&i3d), IconKind::Store), dir.join("vehicles/plow/store_plow.dds"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_are_only_overwritten_when_asked_and_never_in_the_basegame() {
        let dir = temp("write");
        let paths = PathConfig { protected_dirs: vec![dir.join("game")], ..Default::default() };
        let (a, b) = (dir.join("neu/a.dds"), dir.join("b.png"));
        write(&b, "alt");
        let files = [(a.clone(), vec![1]), (b.clone(), vec![2])];
        assert!(write_files(&files, &paths, false).is_err());
        assert!(!a.exists() && std::fs::read(&b).unwrap() == b"alt", "nichts halb geschrieben");
        write_files(&files, &paths, true).unwrap();
        assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()), (vec![1], vec![2]));
        let game = dir.join("game/data/store_x.dds");
        assert!(matches!(write_files(&[(game.clone(), vec![1])], &paths, true), Err(SceneError::ProtectedPath(_))));
        assert!(!game.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn options_are_kept_in_range() {
        let o = IconOptions { margin: f32::NAN, size: 3000, render_size: 100, camera_x: -500.0, ..Default::default() }.sanitized();
        assert_eq!((o.margin, o.size, o.render_size, o.camera_x), (7.0, 3000, 3000, -89.0));
        assert_eq!(IconOptions::default().yaw(), 46.0);
        assert!(IconOptions::preset(IconKind::Mod).center && !IconOptions::default().center);
        let names = |o: &IconOptions| {
            IconJob::outputs(Path::new("x/store_a.dds"), o).into_iter().map(|(p, _)| p.to_string_lossy().replace('\\', "/")).collect::<Vec<_>>()
        };
        assert_eq!(names(&IconOptions { png: true, ..Default::default() }), ["x/store_a.dds", "x/store_a.png"]);
    }
}
