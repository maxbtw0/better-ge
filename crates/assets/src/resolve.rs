//! Pfadauflösung für Texturen.
//!
//! GIANTS referenziert Texturen in der i3d meist als `.png`, auf der Platte liegt aber die gleichnamige
//! `.dds` (die Engine lädt bevorzugt die DDS). Regel: erst `<Stamm>.dds`, dann der exakte Pfad.

use std::path::{Path, PathBuf};

/// Kandidaten in Prüfreihenfolge: `<Stamm>.dds` (falls der Pfad nicht schon `.dds` ist), dann der Pfad selbst.
pub fn texture_candidates(path: &Path) -> Vec<PathBuf> {
    let is_dds = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    let mut out = Vec::with_capacity(2);
    if !is_dds && path.extension().is_some() {
        out.push(path.with_extension("dds"));
    }
    out.push(path.to_path_buf());
    out
}

/// Erster existierender Kandidat (siehe [`texture_candidates`]).
pub fn resolve_texture_path(path: &Path) -> Option<PathBuf> {
    texture_candidates(path).into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_reference_prefers_dds() {
        let dir = std::env::temp_dir().join(format!("assets-resolve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a_diffuse.png");
        assert_eq!(texture_candidates(&png), vec![dir.join("a_diffuse.dds"), png.clone()]);
        assert_eq!(resolve_texture_path(&png), None, "nichts vorhanden");
        std::fs::write(&png, b"x").unwrap();
        assert_eq!(resolve_texture_path(&png), Some(png.clone()), "nur PNG vorhanden");
        std::fs::write(dir.join("a_diffuse.dds"), b"x").unwrap();
        assert_eq!(resolve_texture_path(&png), Some(dir.join("a_diffuse.dds")), "DDS hat Vorrang");
        // Großschreibung der Endung (mapUS hat eine `.PNG`-Referenz)
        let upper = dir.join("a_diffuse.PNG");
        assert_eq!(texture_candidates(&upper)[0], dir.join("a_diffuse.dds"));
        // .dds-Referenz: nur der Pfad selbst
        assert_eq!(texture_candidates(&dir.join("b.dds")), vec![dir.join("b.dds")]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
