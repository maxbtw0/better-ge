//! Bäume des Basegames (`$data/maps/trees/<Art>/<Art>_stageNN.i3d`).

use std::path::Path;

use crate::asset_catalog::humanize;
use crate::PathConfig;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    /// `$data/…`.
    pub file: String,
    pub label: String,
    /// Art, zugleich Überschrift im Katalog.
    pub species: String,
}

const SPECIES: &[(&str, &str)] = &[
    ("americanElm", i18n::tn!("American elm")),
    ("apple", i18n::tn!("Apple")),
    ("aspen", i18n::tn!("Aspen")),
    ("beech", i18n::tn!("Beech")),
    ("betulaErmanii", i18n::tn!("Gold birch")),
    ("boxelder", i18n::tn!("Boxelder")),
    ("cherry", i18n::tn!("Cherry")),
    ("chineseElm", i18n::tn!("Chinese elm")),
    ("deadwood", i18n::tn!("Deadwood")),
    ("downyServiceBerry", i18n::tn!("Serviceberry")),
    ("goldenRain", i18n::tn!("Goldenrain tree")),
    ("japaneseZelkova", i18n::tn!("Japanese zelkova")),
    ("lodgepolePine", i18n::tn!("Lodgepole pine")),
    ("northernCatalpa", i18n::tn!("Northern catalpa")),
    ("oak", i18n::tn!("Oak")),
    ("pinusSylvestris", i18n::tn!("Scots pine")),
    ("pinusTabuliformis", i18n::tn!("Chinese pine")),
    ("shagbarkHickory", i18n::tn!("Shagbark hickory")),
    ("tiliaAmurensis", i18n::tn!("Amur linden")),
    ("treesRavaged", i18n::tn!("Fallen trees")),
];

/// Name eines Baums aus seinem Dateinamen: `oak_stage03_var02.i3d` → „Eiche 3 (Variante 2)“.
pub fn tree_label(file: &str) -> String {
    let stem = file.rsplit(['/', '\\']).next().unwrap_or(file).trim_end_matches(".i3d");
    if let Some(s) = SPECIES.iter().find(|s| stem.strip_suffix("avaged").is_some_and(|n| n.trim_end_matches(['R', 'r', '_']) == s.0)) {
        return t!("{} fallen", i18n::tr(s.1));
    }
    let Some((species, rest)) = stem.split_once("_stage") else {
        return SPECIES.iter().find(|s| s.0 == stem).map_or_else(|| humanize(stem), |s| i18n::tr(s.1).to_string());
    };
    let name = SPECIES.iter().find(|s| s.0 == species).map_or_else(|| humanize(species), |s| i18n::tr(s.1).to_string());
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>().ok();
    let stage = digits(rest).map_or_else(|| rest.to_string(), |n| n.to_string());
    let variant = rest.to_ascii_lowercase().split("var").nth(1).and_then(digits).map_or(String::new(), |v| t!(" (variant {v})"));
    format!("{name} {stage}{variant}")
}

/// Alle Bäume des Spiels nach Art und Wuchsstufe; ohne Setzlinge und Transportbäume.
pub fn basegame_trees(paths: &PathConfig) -> Vec<TreeEntry> {
    let list = |dir: &Path| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v
    };
    let mut out = Vec::new();
    for dir in list(&paths.data_dir.join("maps/trees")) {
        let folder = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !dir.is_dir() || matches!(folder.as_str(), "saplings" | "transport") {
            continue;
        }
        let species = SPECIES.iter().find(|s| s.0 == folder).map_or_else(|| humanize(&folder), |s| i18n::tr(s.1).to_string());
        for f in list(&dir).into_iter().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("i3d"))) {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            out.push(TreeEntry { file: format!("$data/maps/trees/{folder}/{name}"), label: tree_label(&name), species: species.clone() });
        }
    }
    out.sort_by(|a, b| a.species.cmp(&b.species).then(a.file.cmp(&b.file)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_name_species_stage_and_variant() {
        assert_eq!(tree_label("$data/maps/trees/oak/oak_stage03.i3d"), "Oak 3");
        assert_eq!(tree_label("beech_stage06_var02.i3d"), "Beech 6 (variant 2)");
        assert_eq!(tree_label("lodgepolePine_stage02Var2.i3d"), "Lodgepole pine 2 (variant 2)");
        assert_eq!(tree_label("C:/x/meinBaum.i3d"), "Mein Baum");
        assert_eq!(tree_label("americanElm_ravaged.i3d"), "American elm fallen");
    }

    #[test]
    #[ignore = "braucht das Basegame"]
    fn basegame_has_many_trees() {
        let trees = basegame_trees(&PathConfig::default());
        assert!(trees.len() > 70, "{}", trees.len());
        assert!(trees.iter().all(|t| !t.file.contains("apling")));
    }
}
