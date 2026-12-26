//! Leitpfosten-Prefab des Road Toolkit: liegt neben der EXE oder im Einstellungsordner und wird bei Bedarf in den
//! Map-Ordner kopiert. Je Reflektor entsteht eine eigene i3d, alle teilen sich `.shapes` und Texturen.
//!
//! Das mitgelieferte Modell stammt aus „Deutsche Straßen Leitpfosten“ von SbSh.

use std::io;
use std::path::{Path, PathBuf};

use i3dxml::Document;

pub const CREDIT: &str = i18n::tn!("Delineator model: “Deutsche Straßen Leitpfosten” by SbSh");
const SOURCE: &str = "leitpfosten";
/// Ordner in der Map.
const TARGET: &str = "roads/leitpfosten";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reflector {
    #[default]
    White,
    WhiteWildlife,
    Yellow,
}

impl Reflector {
    pub const ALL: [Reflector; 3] = [Self::White, Self::WhiteWildlife, Self::Yellow];

    pub fn label(self) -> &'static str {
        match self {
            Self::White => t!("White"),
            Self::WhiteWildlife => t!("White with wildlife reflector"),
            Self::Yellow => t!("Yellow (side road)"),
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::White => "leitpfosten_weiss.i3d",
            Self::WhiteWildlife => "leitpfosten_wild.i3d",
            Self::Yellow => "leitpfosten_gelb.i3d",
        }
    }

    /// Sichtbare Gruppen des Prefabs.
    fn shows(self, group: &str) -> Option<bool> {
        match group {
            "whiteReflector" => Some(self != Self::Yellow),
            "yellowReflector" => Some(self == Self::Yellow),
            "wildReflector" => Some(self == Self::WhiteWildlife),
            _ => None,
        }
    }

    /// Variante zu einem Verweis der Map; `None` = eigenes Modell.
    pub fn of(filename: &str) -> Option<Reflector> {
        let (dir, file) = filename.rsplit_once('/')?;
        Self::ALL.into_iter().find(|r| dir == TARGET && r.file() == file)
    }
}

/// Ordner mit dem Prefab.
pub fn prefab_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let dirs = [exe, crate::config::config_dir()];
    dirs.into_iter().flatten().map(|d| d.join("prefabs").join(SOURCE)).find(|d| d.join(format!("{SOURCE}.i3d")).is_file())
}

/// Kopiert das Prefab in den Map-Ordner (vorhandene Dateien bleiben) und liefert den Verweis für die i3d.
pub fn install(prefab: &Path, map_dir: &Path, kind: Reflector) -> io::Result<String> {
    let target = map_dir.join(TARGET);
    std::fs::create_dir_all(target.join("textures"))?;
    let copy = |from: PathBuf, to: PathBuf| if to.exists() { Ok(()) } else { std::fs::copy(from, to).map(|_| ()) };
    let shapes = format!("{SOURCE}.i3d.shapes");
    copy(prefab.join(&shapes), target.join(&shapes))?;
    for e in std::fs::read_dir(prefab.join("textures"))? {
        let e = e?;
        copy(e.path(), target.join("textures").join(e.file_name()))?;
    }
    let file = target.join(kind.file());
    if !file.exists() {
        std::fs::write(&file, variant(&std::fs::read(prefab.join(format!("{SOURCE}.i3d")))?, kind)?)?;
    }
    Ok(format!("{TARGET}/{}", kind.file()))
}

fn variant(xml: &[u8], kind: Reflector) -> io::Result<Vec<u8>> {
    let invalid = |e: String| io::Error::new(io::ErrorKind::InvalidData, e);
    let mut doc = Document::from_bytes(xml).map_err(|e| invalid(e.to_string()))?;
    let nodes: Vec<_> = doc.descendants(doc.root()).collect();
    for n in nodes {
        let show = doc.get(n, "name").and_then(|name| kind.shows(&name));
        match show {
            Some(true) => {
                doc.remove_attr(n, "visibility");
            }
            Some(false) => doc.set(n, "visibility", "false"),
            None => {}
        }
    }
    doc.to_bytes().map_err(|e| invalid(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_show_their_reflector_and_share_the_shapes() {
        let base = std::env::temp_dir().join("bettereditor_road_models");
        let _ = std::fs::remove_dir_all(&base);
        let (prefab, map) = (base.join("prefab"), base.join("map"));
        std::fs::create_dir_all(prefab.join("textures")).unwrap();
        std::fs::write(prefab.join("textures/a.dds"), b"dds").unwrap();
        std::fs::write(prefab.join("leitpfosten.i3d.shapes"), b"shapes").unwrap();
        std::fs::write(prefab.join("leitpfosten.i3d"), r#"<i3D name="p"><Scene><TransformGroup name="whiteReflector" visibility="false" nodeId="1"/><TransformGroup name="yellowReflector" nodeId="2"/><TransformGroup name="wildReflector" nodeId="3"/></Scene></i3D>"#).unwrap();
        let hidden = |kind| {
            let link = install(&prefab, &map, kind).unwrap();
            assert_eq!(Reflector::of(&link), Some(kind));
            let text = std::fs::read_to_string(map.join(link)).unwrap();
            ["white", "yellow", "wild"].map(|g| text.split(&format!("{g}Reflector\"")).nth(1).unwrap().split("/>").next().unwrap().contains("visibility"))
        };
        assert_eq!(hidden(Reflector::White), [false, true, true]);
        assert_eq!(hidden(Reflector::WhiteWildlife), [false, true, false]);
        assert_eq!(hidden(Reflector::Yellow), [true, false, true]);
        assert!(map.join("roads/leitpfosten/leitpfosten.i3d.shapes").is_file() && map.join("roads/leitpfosten/textures/a.dds").is_file());
        assert_eq!(Reflector::of("props/pole.i3d"), None);
    }
}
