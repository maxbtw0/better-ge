//! Icons der Werkzeugleiste (eigene PNGs aus `%APPDATA%/Better GE/icons/` oder mitgelieferte Symbole) und die
//! anheftbaren Skripte.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use egui_phosphor::regular as icons;
use scripting::{Script, ScriptFolder};

use crate::toolbar::{ToolbarConfig, ToolbarItem};

/// Verweis auf ein mitgeliefertes Symbol bzw. eine Datei im Icon-Ordner ([`ToolbarConfig::icons`]).
pub const SYMBOL: &str = "symbol:";
pub const FILE: &str = "file:";

/// Auswahl mitgelieferter Symbole (Name in den Einstellungen → Zeichen).
pub const SYMBOLS: &[(&str, &str)] = &[
    ("script", icons::SCROLL), ("code", icons::CODE), ("terminal", icons::TERMINAL_WINDOW), ("lightning", icons::LIGHTNING),
    ("star", icons::STAR), ("heart", icons::HEART), ("flag", icons::FLAG), ("pin", icons::MAP_PIN),
    ("wrench", icons::WRENCH), ("hammer", icons::HAMMER), ("toolbox", icons::TOOLBOX), ("gear", icons::GEAR),
    ("magic", icons::MAGIC_WAND), ("ruler", icons::RULER), ("scissors", icons::SCISSORS), ("brush", icons::PAINT_BRUSH),
    ("tree", icons::TREE), ("evergreen", icons::TREE_EVERGREEN), ("plant", icons::PLANT), ("mountains", icons::MOUNTAINS),
    ("road", icons::ROAD_HORIZON), ("path", icons::PATH), ("fence", icons::GRID_FOUR), ("drop", icons::DROP),
    ("house", icons::HOUSE), ("barn", icons::BARN), ("tractor", icons::TRACTOR), ("truck", icons::TRUCK),
    ("cube", icons::CUBE), ("sphere", icons::SPHERE), ("copy", icons::COPY), ("stack", icons::STACK),
    ("shuffle", icons::SHUFFLE), ("rotate", icons::ARROWS_CLOCKWISE), ("move", icons::ARROWS_OUT_CARDINAL), ("align", icons::ALIGN_BOTTOM),
    ("down", icons::ARROW_LINE_DOWN), ("rename", icons::TEXT_AA), ("numbers", icons::LIST_NUMBERS), ("export", icons::EXPORT),
    ("eye", icons::EYE), ("camera", icons::CAMERA), ("light", icons::LIGHTBULB), ("check", icons::CHECK_CIRCLE),
];

/// Ordner für eigene Icons im Nutzerordner.
pub fn user_dir() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("icons"))
}

/// Legt den Icon-Ordner an und öffnet ihn im Explorer.
pub fn open_user_dir() -> std::io::Result<PathBuf> {
    let dir = user_dir().ok_or_else(|| std::io::Error::other(t!("No configuration directory found")))?;
    std::fs::create_dir_all(&dir)?;
    #[cfg(windows)]
    if !crate::background::blocked("Explorer") {
        std::process::Command::new("explorer").arg(&dir).spawn()?;
    }
    Ok(dir)
}

/// PNG-Dateien eines Ordners, sortiert (nur die Dateinamen). Fehlender Ordner = leer.
pub fn files_in(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .filter_map(|p| p.file_name()?.to_str().map(str::to_string))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// Ein Skript, das sich an die Leiste heften lässt.
#[derive(Clone)]
pub struct ScriptEntry {
    /// `std:Ordner/Name` (eingebaut) bzw. `user:Ordner/Name`.
    pub key: String,
    pub script: Script,
}

/// Alle Skripte beider Menüzweige in Menüreihenfolge.
pub fn script_entries(standard: &ScriptFolder, user: &ScriptFolder) -> Vec<ScriptEntry> {
    fn walk(prefix: &str, folder: &ScriptFolder, out: &mut Vec<ScriptEntry>) {
        for sub in &folder.folders {
            walk(prefix, sub, out);
        }
        for script in &folder.scripts {
            let path: Vec<&str> = script.folder.iter().map(String::as_str).chain([script.name.as_str()]).collect();
            out.push(ScriptEntry { key: format!("{prefix}:{}", path.join("/")), script: script.clone() });
        }
    }
    let mut out = Vec::new();
    walk("std", standard, &mut out);
    walk("user", user, &mut out);
    out
}

pub enum Icon {
    Glyph(&'static str),
    Image(TextureHandle),
}

/// Geladene Icon-Dateien. Neu anlegen, um geänderte Dateien zu übernehmen.
#[derive(Default)]
pub struct IconCache(HashMap<String, Option<TextureHandle>>);

impl IconCache {
    /// Icon eines Eintrags: das zugeordnete, sonst (auch wenn die Datei fehlt) das Standardsymbol.
    pub fn resolve(&mut self, ctx: &egui::Context, config: &ToolbarConfig, item: &ToolbarItem) -> Icon {
        self.resolve_in(ctx, user_dir().as_deref(), config.icons.get(&item.key()).map(String::as_str)).unwrap_or(Icon::Glyph(item.icon()))
    }

    pub fn resolve_in(&mut self, ctx: &egui::Context, dir: Option<&Path>, reference: Option<&str>) -> Option<Icon> {
        let reference = reference?;
        if let Some(name) = reference.strip_prefix(SYMBOL) {
            return SYMBOLS.iter().find(|(n, _)| *n == name).map(|(_, glyph)| Icon::Glyph(glyph));
        }
        let name = reference.strip_prefix(FILE)?;
        let texture = self.0.entry(name.to_string()).or_insert_with(|| {
            let path = dir?.join(name);
            load(ctx, &path).map_err(|e| tracing::warn!("Icon {}: {e}", path.display())).ok()
        });
        texture.clone().map(Icon::Image)
    }
}

fn load(ctx: &egui::Context, path: &Path) -> Result<TextureHandle, String> {
    let (w, h, rgba) = assets::load_rgba(path, 128).map_err(|e| e.to_string())?;
    let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    Ok(ctx.load_texture(format!("toolbar:{}", path.display()), image, TextureOptions::LINEAR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_script_has_its_own_key() {
        let standard = ScriptFolder::build("Default scripts", scripting::builtin_scripts());
        let entries = script_entries(&standard, &ScriptFolder::default());
        assert_eq!(entries.len(), scripting::builtin_scripts().len());
        let keys: std::collections::HashSet<_> = entries.iter().map(|e| &e.key).collect();
        assert_eq!(keys.len(), entries.len());
        assert!(entries.iter().any(|e| e.key == "std:Splines/Parallel Spline"), "{keys:?}");
        assert!(entries.iter().any(|e| e.script.name == "Place Objects on Terrain"), "hinter „Auf Terrain setzen“");
    }

    #[test]
    fn png_files_from_the_icon_folder_become_images() {
        let dir = std::env::temp_dir().join(format!("bge-icons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut encoder = png::Encoder::new(std::fs::File::create(dir.join("zaun.png")).unwrap(), 4, 4);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&[200; 64]).unwrap();
        std::fs::write(dir.join("notiz.txt"), "").unwrap();
        assert_eq!(files_in(&dir), ["zaun.png"]);

        let ctx = egui::Context::default();
        let mut cache = IconCache::default();
        assert!(matches!(cache.resolve_in(&ctx, Some(&dir), Some("file:zaun.png")), Some(Icon::Image(_))));
        assert!(matches!(cache.resolve_in(&ctx, Some(&dir), Some("symbol:tree")), Some(Icon::Glyph(g)) if g == icons::TREE));
        assert!(cache.resolve_in(&ctx, Some(&dir), Some("file:fehlt.png")).is_none(), "fehlende Datei: Standardsymbol");
        assert!(cache.resolve_in(&ctx, Some(&dir), None).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
