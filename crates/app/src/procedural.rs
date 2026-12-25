//! Prozedurale Platzierung als Pinsel: Preset frei malen oder Masken malen, die Regeln füllen. Bedient wird er in den
//! Terrain Brushes, Presets und Regeln legt das Fenster [`crate::panels::procedural`] fest. Platzierung und Regeln liegen in [`scene::procedural`].
//!
//! Eingabe, Pinselkreis und Undo pro Strich übernimmt [`crate::terrain_brush`] (Reiter `Placement`).

use eframe::egui::{self, Color32};
use render::glam::{Vec2, Vec3};
use scene::procedural::{self as pp, Area, PlaceOptions, PlaceStats, Preset, Rule, Source, TreeIndex};
use scene::{MapDocument, SceneError};
use serde::{Deserialize, Serialize};

use crate::gizmo::View;
use crate::panels::OpenMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Preset direkt malen, ohne Maske.
    #[default]
    Free,
    /// Masken malen und Regeln ausführen, wie im GE.
    Masks,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Free, Mode::Masks];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Free => "Frei",
            Mode::Masks => "Auf Maske",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Mode::Free => "Eine Zusammenstellung direkt auf die Map malen. Es entsteht keine Maske.",
            Mode::Masks => "Wie im GIANTS Editor: Eine Maske legt fest, wo platziert wird. Regeln füllen sie und lassen sich jederzeit neu ausführen.",
        }
    }
}

/// Gespeicherte Einstellungen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProceduralConfig {
    pub mode: Mode,
    pub presets: Vec<Preset>,
    pub selected: usize,
    /// Gesperrt: Texturen, Foliage, Bäume (`LOCK_…`).
    pub locks: u32,
    pub skip_fields: bool,
    pub use_block_mask: bool,
    pub replace_foliage: bool,
    /// TransformGroup für Bäume.
    pub target: String,
    /// Regeln schon beim Malen der Maske ausführen (GE „On the Fly“).
    pub live: bool,
    /// Beim Radieren der Maske auch das Platzierte entfernen (GE „Unmasked löschen“).
    pub clear_erased: bool,
    pub show_mask: bool,
    /// Eigene i3ds im Katalog.
    pub custom: Vec<String>,
}

impl Default for ProceduralConfig {
    fn default() -> Self {
        let o = PlaceOptions::default();
        Self {
            mode: Mode::Free,
            presets: vec![starter()],
            selected: 0,
            locks: 0,
            skip_fields: o.skip_fields,
            use_block_mask: o.use_block_mask,
            replace_foliage: o.replace_foliage,
            target: o.target,
            live: true,
            clear_erased: true,
            show_mask: true,
            custom: Vec::new(),
        }
    }
}

/// Beispiel für den ersten Start, nur mit Bäumen: Sie gibt es auf jeder Map.
fn starter() -> Preset {
    let mut p = Preset { name: "Mischwald".into(), ..Default::default() };
    for (tree, stages) in [("beech", [2, 4]), ("oak", [2, 4]), ("pinusSylvestris", [3, 5])] {
        for s in stages {
            p.add(Source::Tree { file: format!("$data/maps/trees/{tree}/{tree}_stage{s:02}.i3d") });
        }
    }
    p.items.iter_mut().for_each(|i| (i.scale_min, i.scale_max) = (0.9, 1.1));
    p
}

impl ProceduralConfig {
    pub fn options(&self) -> PlaceOptions {
        PlaceOptions {
            target: self.target.clone(),
            locks: self.locks,
            use_block_mask: self.use_block_mask,
            skip_fields: self.skip_fields,
            replace_foliage: self.replace_foliage,
        }
    }

    pub fn preset(&self) -> Option<&Preset> {
        self.presets.get(self.selected)
    }

    /// Fügt ein Preset mit freiem Namen hinzu und wählt es aus.
    pub fn add_preset(&mut self, mut preset: Preset) {
        let base = if preset.name.trim().is_empty() { "Preset".to_string() } else { preset.name.trim().to_string() };
        let taken = |n: &str| self.presets.iter().any(|p| p.name == n);
        preset.name = if taken(&base) { (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).expect("unendlich") } else { base };
        self.presets.push(preset);
        self.selected = self.presets.len() - 1;
    }
}

/// Was der Pinsel im Maskenmodus malt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaskTarget {
    Mask(String),
    /// Blockmaske: sperrt, was unter „Sperren“ angekreuzt ist.
    Block,
}

/// Regeln der Map, neu gelesen, wenn sich die Szene ändert.
#[derive(Default)]
struct RuleCache {
    key: Option<(u64, std::path::PathBuf)>,
    rules: Vec<Rule>,
}

#[derive(Default)]
pub struct ProceduralState {
    pub target: Option<MaskTarget>,
    /// Was die Blockmaske sperrt.
    pub block_bits: u32,
    pub rule: usize,
    /// Im Fenster ist eine Regel der Map gewählt, sonst ein Preset.
    pub editing_rule: bool,
    /// Frei gemalte Regel der Map (Name), sonst das gewählte Preset.
    pub free_rule: Option<String>,
    cache: RuleCache,
    /// Nur während eines Strichs.
    trees: Option<TreeIndex>,
    stats: PlaceStats,
    mask_failed: Option<u32>,
}

fn text(e: SceneError) -> String {
    e.to_string()
}

impl ProceduralState {
    pub fn reset(&mut self) {
        *self = Self { block_bits: self.block_bits, ..Default::default() };
    }

    /// Regeln der Map.
    pub fn rules(&mut self, map: &MapDocument) -> &[Rule] {
        let key = (map.scene_revision(), map.path().map(|p| p.to_path_buf()).unwrap_or_default());
        if self.cache.key.as_ref() != Some(&key) {
            self.cache = RuleCache { key: Some(key), rules: map.placement_rules() };
        }
        &self.cache.rules
    }

    /// Gewählte Maske, ersatzweise die erste.
    pub fn mask_target(&self, map: &MapDocument) -> Option<MaskTarget> {
        let masks = map.placement_masks();
        match &self.target {
            Some(MaskTarget::Block) => Some(MaskTarget::Block),
            Some(MaskTarget::Mask(n)) if masks.iter().any(|m| &m.name == n) => self.target.clone(),
            _ => masks.into_iter().next().map(|m| MaskTarget::Mask(m.name)),
        }
    }

    /// Was der Pinsel beim freien Malen platziert.
    pub fn free_preset(&mut self, cfg: &ProceduralConfig, map: &MapDocument) -> Option<Preset> {
        let name = self.free_rule.clone();
        let rule = name.and_then(|n| self.rules(map).iter().find(|r| r.editable() && r.preset.name == n).map(|r| r.preset.clone()));
        rule.or_else(|| cfg.preset().cloned())
    }

    pub fn stroke_label(mode: Mode) -> &'static str {
        match mode {
            Mode::Free => "Preset malen",
            Mode::Masks => "Maske malen",
        }
    }

    pub fn begin(&mut self) {
        self.trees = None;
        self.stats = PlaceStats::default();
    }

    /// Ende des Strichs: Zusammenfassung für die Statuszeile, falls etwas platziert wurde.
    pub fn end(&mut self) -> Option<(bool, String)> {
        self.trees = None;
        let s = std::mem::take(&mut self.stats);
        if let Some(why) = s.skipped.first() {
            return Some((false, why.clone()));
        }
        (s != PlaceStats::default()).then(|| (true, s.text()))
    }

    /// Ein Pinselzug. `add`: platzieren bzw. Maske malen, sonst entfernen.
    pub fn dab(&mut self, cfg: &ProceduralConfig, o: &mut OpenMap, brush: scene::brush::Brush, from: Vec2, to: Vec2, add: bool) -> Result<(), String> {
        let capsule = pp::Capsule { brush, from, to };
        let (min, max) = capsule.bounds();
        let weight = |p: Vec2| capsule.weight(p);
        let area = Area { min, max, weight: &weight };
        match cfg.mode {
            Mode::Free => self.free(cfg, &mut o.map, &area, add),
            Mode::Masks => self.masks(cfg, &mut o.map, &area, add),
        }
    }

    fn free(&mut self, cfg: &ProceduralConfig, map: &mut MapDocument, area: &Area<'_>, add: bool) -> Result<(), String> {
        let preset = &self.free_preset(cfg, map).ok_or("Kein Preset gewählt")?;
        if preset.items.is_empty() {
            return Err("Die Zusammenstellung ist leer – „Regeln bearbeiten“ öffnet den Katalog".into());
        }
        let o = cfg.options();
        let trees = self.trees.get_or_insert_with(|| map.tree_index(&o, &[preset]));
        let s = if add { map.place_preset(preset, area, &o, trees) } else { map.clear_placed(&[preset], area, &o, trees) };
        self.stats.add(s.map_err(text)?);
        Ok(())
    }

    fn masks(&mut self, cfg: &ProceduralConfig, map: &mut MapDocument, area: &Area<'_>, add: bool) -> Result<(), String> {
        let name = match self.mask_target(map).ok_or("Zuerst im Fenster „Prozedurale Platzierung“ eine Maske anlegen")? {
            MaskTarget::Block => {
                if self.block_bits == 0 {
                    return Err("Unter „Sperren“ ankreuzen, was gesperrt werden soll".into());
                }
                let id = map.ensure_block_mask().map_err(text)?;
                let value = if add { self.block_bits } else { 0 };
                return map.paint_placement_mask(id, area, self.block_bits, value).map(|_| ()).map_err(text);
            }
            MaskTarget::Mask(n) => n,
        };
        let id = map.placement_masks().into_iter().find(|m| m.name == name).ok_or("Maske fehlt")?.file_id;
        let changed = map.paint_placement_mask(id, area, pp::MASK_FULL, if add { pp::MASK_FULL } else { 0 }).map_err(text)?;
        if changed == 0 || !(if add { cfg.live } else { cfg.clear_erased }) {
            return Ok(());
        }
        let o = cfg.options();
        let rules: Vec<Rule> = self.rules(map).iter().filter(|r| r.mask == name && r.enabled && r.editable()).cloned().collect();
        let presets: Vec<&Preset> = rules.iter().map(|r| &r.preset).collect();
        let trees = self.trees.get_or_insert_with(|| map.tree_index(&o, &presets));
        let s = if add {
            map.run_placement_rules(&rules, &o, Some((area.min, area.max)), false, trees, None).map_err(text)?
        } else {
            // Der weiche Pinselrand lässt einzelne Texel stehen; aufgeräumt wird genau dort, wo die Maske jetzt leer ist.
            let (geo, mask) = (map.terrain_geo().ok_or("kein Terrain")?, map.plane(id).ok_or("Maske nicht geladen")?.clone());
            let m = scene::brush::RasterMap::texels(geo, mask.width(), mask.height());
            let empty = |p: Vec2| ((area.weight)(p) > 0.0 && m.texel(p).is_some_and(|(x, y)| mask.get(x, y) == 0)) as u8 as f32;
            map.clear_placed(&presets, &Area { min: area.min, max: area.max, weight: &empty }, &o, trees).map_err(text)?
        };
        self.stats.add(s);
        Ok(())
    }

    /// Führt alle eingeschalteten Regeln auf der ganzen Map aus (ein Undo-Schritt).
    pub fn run_all(&mut self, cfg: &ProceduralConfig, open: &mut OpenMap) -> Result<PlaceStats, String> {
        let terrain = open.terrain.clone();
        let height = |x: f32, z: f32| terrain.as_deref().and_then(|t| t.height_at_world(x, z));
        let mut python = |map: &mut MapDocument, r: &Rule, o: &PlaceOptions| {
            let result = scripting::run_placement_rule(scripting::Context { map, terrain_height: Some(&height) }, r, o);
            let lines = result.as_ref().map_or_else(|e| &e.lines, |o| &o.lines);
            lines.iter().for_each(|l| tracing::info!("[{}] {l}", r.preset.name));
            // Die ganze Rückverfolgung steht im Log, im Fenster nur die eigentliche Meldung.
            result.map(|_| ()).map_err(|e| {
                tracing::error!("Python-Regel „{}“: {}", r.preset.name, e.message);
                e.message.lines().last().unwrap_or_default().to_string()
            })
        };
        let map = &mut open.map;
        let rules = self.rules(map).to_vec();
        if !rules.iter().any(|r| r.enabled) {
            return Err("keine Regel eingeschaltet".into());
        }
        if rules.iter().any(|r| r.enabled && r.preset.has(pp::Kind::Texture)) && map.terrain_weights().is_none() {
            return Err("Die Textur-Weights werden noch geladen".into());
        }
        let o = cfg.options();
        let presets: Vec<&Preset> = rules.iter().map(|r| &r.preset).collect();
        let mut trees = map.tree_index(&o, &presets);
        map.with_stroke("Platzierungsregeln ausführen", |m| m.run_placement_rules(&rules, &o, None, true, &mut trees, Some(&mut python))).map_err(text)
    }

    /// Angezeigte Maske laden.
    pub fn prepare(&mut self, cfg: &ProceduralConfig, map: &mut MapDocument) -> Result<(), String> {
        let Some(id) = self.shown_mask(cfg, map) else { return Ok(()) };
        if map.plane(id).is_some() || self.mask_failed == Some(id) {
            return Ok(());
        }
        map.load_plane(id).map_err(|e| {
            self.mask_failed = Some(id);
            format!("Maske lässt sich nicht laden: {e}")
        })
    }

    fn shown_mask(&self, cfg: &ProceduralConfig, map: &MapDocument) -> Option<u32> {
        if cfg.mode != Mode::Masks || !cfg.show_mask {
            return None;
        }
        match self.mask_target(map)? {
            MaskTarget::Block => map.block_mask(),
            MaskTarget::Mask(n) => map.placement_masks().into_iter().find(|m| m.name == n).map(|m| m.file_id),
        }
    }

    /// Färbt die gewählte Maske rund um den Pinsel ein: grün, gesperrte Stellen rot.
    pub fn paint(&self, cfg: &ProceduralConfig, painter: &egui::Painter, o: &OpenMap, view: &View, hover: Option<Vec3>) {
        let Some(id) = self.shown_mask(cfg, &o.map) else { return };
        let block = self.target == Some(MaskTarget::Block);
        let bits = if self.block_bits == 0 { 7 } else { self.block_bits };
        crate::terrain_brush::paint_plane(painter, o, view, id, hover, |v| {
            let (on, color) = if block { ((v & bits) as f32 / bits as f32, Color32::from_rgb(225, 70, 60)) } else { (v as f32 / 255.0, Color32::from_rgb(70, 200, 90)) };
            (on > 0.0).then(|| color.gamma_multiply(0.15 + 0.3 * on))
        });
    }
}

/// Eigene Python-Skripte neben der Map, als Pfade relativ zu ihr.
pub fn scripts(map: &MapDocument) -> Vec<String> {
    let dir = map.base_dir().join(pp::SCRIPT_DIR);
    let names = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    let mut list: Vec<String> = names.filter(|n| n.to_ascii_lowercase().ends_with(".py")).map(|n| format!("{}/{n}", pp::SCRIPT_DIR)).collect();
    list.sort();
    list
}

/// Legt ein Skript aus der Vorlage an und gibt seinen Pfad relativ zur Map zurück. Vorhandene bleiben unberührt.
pub fn new_script(map: &MapDocument, name: &str) -> Result<String, String> {
    if map.path().is_none() {
        return Err("Bitte zuerst die Map speichern: Das Skript liegt neben ihr".into());
    }
    let clean: String = name.trim().chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let base = if clean.is_empty() { "regel".to_string() } else { clean };
    let dir = map.base_dir().join(pp::SCRIPT_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = (1..).map(|i| if i == 1 { format!("{base}.py") } else { format!("{base}_{i}.py") }).find(|f| !dir.join(f).exists()).expect("unendlich");
    std::fs::write(dir.join(&file), include_str!("procedural_rule.py")).map_err(|e| e.to_string())?;
    Ok(format!("{}/{file}", pp::SCRIPT_DIR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_names_stay_unique_and_the_new_one_is_selected() {
        let mut c = ProceduralConfig::default();
        assert!(c.preset().is_some_and(|p| p.items.len() == 6));
        c.add_preset(starter());
        assert_eq!((c.preset().unwrap().name.as_str(), c.selected), ("Mischwald 2", 1));
        c.add_preset(Preset::default());
        assert_eq!(c.preset().unwrap().name, "Preset");
    }
}
