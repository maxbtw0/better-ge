//! Prozedurale Platzierung: Bäume, Foliage und Bodentexturen nach Prozentanteilen verteilen.
//!
//! Zwei Wege führen zum selben Ergebnis ([`place`]):
//! - **Freies Malen:** ein [`Preset`] wird direkt unter dem Pinsel platziert, ganz ohne Maske.
//! - **Masken** wie im GIANTS Editor: gemalt wird eine Graustufen-PNG, Regeln ([`rules`]) füllen sie mit einem Preset.
//!   Masken und Regeln stehen im GE-Format in der i3d (`<ProceduralPlacementMasks>`, `<ProceduralPlacement>`).
//!
//! Was an einer Stelle liegt, hängt nur von Position, Preset und Startwert ab. Mehrfaches Übermalen verdichtet deshalb
//! nichts und ändert die Anteile nicht.

mod catalog;
mod masks;
mod place;
mod rules;

pub use catalog::{basegame_trees, tree_label, TreeEntry};
pub use masks::{MaskInfo, LOCK_FOLIAGE, LOCK_TEXTURE, LOCK_TREES, MASK_FULL};
pub use place::{Area, Capsule, PlaceOptions, PlaceStats, ScriptRunner, TreeIndex};
pub use rules::{Rule, RuleNoise, RuleScript};

use serde::{Deserialize, Serialize};

/// TransformGroup, in die der GE platzierte i3ds legt [V mapAS, mapEU].
pub const TARGET_GROUP: &str = "procGenGroup";

/// Ordner neben der Map für eigene Python-Regeln.
pub const SCRIPT_DIR: &str = "placementScripts";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Tree,
    Foliage,
    Texture,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Tree, Kind::Foliage, Kind::Texture];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Tree => t!("Trees and objects"),
            Kind::Foliage => t!("Foliage"),
            Kind::Texture => t!("Textures"),
        }
    }
}

/// Was platziert wird.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    /// i3d als ReferenceNode: `$data/…`, relativ zur Map oder absolut (wird beim Platzieren neben die Map kopiert).
    Tree { file: String },
    /// FoliageType mit Wachstumszustand (1 = erster Zustand der Foliage-XML).
    Foliage { name: String, state: u32 },
    /// CombinedLayer oder einzelner Layer.
    Texture { name: String },
    /// Regelobjekt des GE, das Better GE nicht kennt (z. B. `terrainDetail`). Bleibt in der Regel erhalten.
    Other { object: String },
}

impl Source {
    pub fn kind(&self) -> Kind {
        match self {
            Source::Tree { .. } => Kind::Tree,
            Source::Texture { .. } => Kind::Texture,
            Source::Foliage { .. } | Source::Other { .. } => Kind::Foliage,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub source: Source,
    /// Anteil innerhalb seiner Art, zusammen 100.
    pub percent: f32,
    /// Bäume: Abstand (m) zu gleichen Objekten; zwischen verschiedenen gilt der Mittelwert.
    pub spacing: f32,
    pub scale_min: f32,
    pub scale_max: f32,
    /// Weitere Attribute des GE-Regelobjekts (`childRule`, `childMinCount` …).
    #[serde(skip)]
    pub extra: Vec<(String, String)>,
}

impl Default for Item {
    fn default() -> Self {
        Self::new(Source::Other { object: String::new() })
    }
}

impl Item {
    pub fn new(source: Source) -> Self {
        let spacing = match &source {
            Source::Tree { file } => default_spacing(file),
            _ => 0.0,
        };
        Self { source, percent: 100.0, spacing, scale_min: 1.0, scale_max: 1.0, extra: Vec::new() }
    }
}

/// Üblicher Abstand (m) eines Baums aus der Wuchsstufe im Dateinamen (`oak_stage03.i3d`); Werte wie die Typen
/// `smallTrees` bis `parentTrees` in den Basegame-Maps.
pub fn default_spacing(file: &str) -> f32 {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file).to_ascii_lowercase();
    let stage = name.split("stage").nth(1).and_then(|s| s.get(..2)).and_then(|s| s.parse::<usize>().ok());
    match stage {
        Some(s) => [2.0, 2.0, 4.0, 6.0, 8.0, 10.0][s.min(5)],
        None => 5.0,
    }
}

/// Zusammenstellung aus Bäumen, Foliage und Texturen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub items: Vec<Item>,
    /// Dichte je [`Kind`] in Prozent: so viel der Fläche (Bäume: der freien Plätze) wird belegt.
    pub density: [f32; 3],
    /// Größe zusammenhängender Flecken je [`Kind`] in m; 0 = jeder Texel für sich.
    pub patch: [f32; 3],
    /// Neigung (Grad), von–bis.
    pub slope: (f32, f32),
    pub seed: u32,
}

impl Default for Preset {
    fn default() -> Self {
        Self { name: String::new(), items: Vec::new(), density: [100.0; 3], patch: [0.0, 0.0, 3.0], slope: (0.0, 90.0), seed: 1 }
    }
}

impl Preset {
    pub fn of(&self, kind: Kind) -> impl Iterator<Item = (usize, &Item)> + '_ {
        self.items.iter().enumerate().filter(move |(_, i)| i.source.kind() == kind)
    }

    pub fn has(&self, kind: Kind) -> bool {
        self.of(kind).next().is_some()
    }

    /// Fügt eine Quelle mit gleichem Anteil wie der Durchschnitt hinzu. `false`: ist schon enthalten.
    pub fn add(&mut self, source: Source) -> bool {
        if self.items.iter().any(|i| i.source == source) {
            return false;
        }
        let kind = source.kind();
        self.items.push(Item { percent: 0.0, ..Item::new(source) });
        let n = self.of(kind).count();
        self.set_percent(self.items.len() - 1, 100.0 / n as f32);
        true
    }

    pub fn remove(&mut self, index: usize) {
        let kind = self.items.remove(index).source.kind();
        self.normalize(kind);
    }

    /// Setzt einen Anteil; die übrigen derselben Art teilen sich den Rest im bisherigen Verhältnis.
    pub fn set_percent(&mut self, index: usize, value: f32) {
        let kind = self.items[index].source.kind();
        let others: Vec<usize> = self.of(kind).map(|(i, _)| i).filter(|&i| i != index).collect();
        let value = if others.is_empty() { 100.0 } else { value.clamp(0.0, 100.0) };
        self.items[index].percent = value;
        let sum: f32 = others.iter().map(|&i| self.items[i].percent.max(0.0)).sum();
        for &i in &others {
            let share = if sum > 1e-3 { self.items[i].percent.max(0.0) / sum } else { 1.0 / others.len() as f32 };
            self.items[i].percent = share * (100.0 - value);
        }
    }

    /// Anteile einer Art auf zusammen 100 bringen.
    pub fn normalize(&mut self, kind: Kind) {
        let sum: f32 = self.of(kind).map(|(_, i)| i.percent.max(0.0)).sum();
        let n = self.of(kind).count() as f32;
        for i in self.items.iter_mut().filter(|i| i.source.kind() == kind) {
            i.percent = if sum > 1e-3 { i.percent.max(0.0) / sum * 100.0 } else { 100.0 / n };
        }
    }

    /// Alle Anteile einer Art gleich groß.
    pub fn equalize(&mut self, kind: Kind) {
        let n = self.of(kind).count().max(1) as f32;
        self.items.iter_mut().filter(|i| i.source.kind() == kind).for_each(|i| i.percent = 100.0 / n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(name: &str) -> Source {
        Source::Texture { name: name.into() }
    }

    #[test]
    fn percentages_always_add_up_to_100_within_a_kind() {
        let mut p = Preset::default();
        for n in ["A", "B", "C"] {
            assert!(p.add(tex(n)));
        }
        assert!(!p.add(tex("A")), "doppelt");
        p.add(Source::Foliage { name: "grass".into(), state: 3 });
        let of = |p: &Preset, k| p.of(k).map(|(_, i)| (i.percent * 100.0).round() / 100.0).collect::<Vec<_>>();
        assert!(of(&p, Kind::Texture).iter().all(|v| (v - 33.33).abs() < 1e-3));
        assert_eq!(of(&p, Kind::Foliage), [100.0], "eigene Art, eigene 100 %");
        p.set_percent(0, 50.0);
        assert_eq!(of(&p, Kind::Texture), [50.0, 25.0, 25.0]);
        p.set_percent(0, 100.0);
        p.set_percent(0, 40.0);
        assert_eq!(of(&p, Kind::Texture), [40.0, 30.0, 30.0], "auch wenn die anderen auf 0 standen");
        p.remove(0);
        assert_eq!(of(&p, Kind::Texture), [50.0, 50.0]);
        p.set_percent(2, 10.0);
        assert_eq!(of(&p, Kind::Foliage), [100.0], "ein einzelner Eintrag hat immer 100 %");
    }

    #[test]
    fn spacing_follows_the_growth_stage() {
        assert_eq!(default_spacing("$data/maps/trees/oak/oak_stage01.i3d"), 2.0);
        assert_eq!(default_spacing("beech_stage06_var02.i3d"), 10.0);
        assert_eq!(default_spacing("trees/meinBaum.i3d"), 5.0);
    }
}
