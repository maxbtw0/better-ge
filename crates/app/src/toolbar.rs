//! Werkzeugleiste unter der Menüleiste. Inhalt und Reihenfolge sind in den Einstellungen frei wählbar;
//! Einträge, die gerade nicht möglich sind, werden ausgegraut.

use std::collections::BTreeMap;

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use serde::{Deserialize, Serialize};

use crate::gizmo::{GizmoMode, GizmoSettings, GizmoSpace};
use crate::keybinds::{Command, Keybinds};
use crate::toolbar_icons::{Icon, IconCache, ScriptEntry};

/// Ein Eintrag der Werkzeugleiste.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolbarItem {
    Separator,
    New,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    GizmoAll,
    GizmoMove,
    GizmoRotate,
    GizmoScale,
    GizmoSpace,
    Snap,
    TransferAttributes,
    PaintTerrain,
    PaintTexture,
    PaintFoliage,
    PaintInfoLayer,
    PaintPlacement,
    PlaceOnTerrain,
    Duplicate,
    Group,
    Wireframe,
    Collisions,
    Blender,
    Hide,
    Lights,
    /// Angeheftetes Python-Skript (Schlüssel aus [`script_entries`]).
    Script(String),
}

use ToolbarItem::*;

impl ToolbarItem {
    /// Alle Einträge außer dem Trenner (der beliebig oft vorkommen darf).
    pub const ALL: [ToolbarItem; 26] = [
        New, Open, Save, SaveAs, Undo, Redo, GizmoAll, GizmoMove, GizmoRotate, GizmoScale, GizmoSpace, Snap, TransferAttributes, PaintTerrain,
        PaintTexture, PaintFoliage, PaintInfoLayer, PaintPlacement, PlaceOnTerrain, Duplicate, Group, Wireframe, Collisions, Blender, Hide, Lights,
    ];

    /// Schlüssel für die Icon-Zuordnung.
    pub fn key(&self) -> String {
        match self {
            Script(key) => key.clone(),
            item => format!("{item:?}"),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Separator => "Trenner",
            New => "Neue I3D",
            Open => "Öffnen",
            Save => "Speichern",
            SaveAs => "Speichern unter",
            Undo => "Rückgängig",
            Redo => "Wiederholen",
            GizmoAll => "Transformieren: alles",
            GizmoMove => "Verschieben",
            GizmoRotate => "Drehen",
            GizmoScale => "Skalieren",
            GizmoSpace => "Achsen: Objekt/Welt",
            Snap => "Raster",
            TransferAttributes => "Attribute übertragen",
            PaintTerrain => "Terrain formen",
            PaintTexture => "Bodentextur malen",
            PaintFoliage => "Foliage malen",
            PaintInfoLayer => "Info-Layer malen",
            PaintPlacement => "Prozedurale Platzierung",
            PlaceOnTerrain => "Auf Terrain setzen",
            Duplicate => "Duplizieren",
            Group => "Gruppieren",
            Wireframe => "Wireframe umschalten",
            Collisions => "Kollisionen anzeigen",
            Blender => "In Blender öffnen",
            Hide => "Aus-/Einblenden",
            Lights => "Lichter anzeigen",
            Script(_) => "Skript",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Separator => "|",
            New => icons::FILE_PLUS,
            Open => icons::FOLDER_OPEN,
            Save => icons::FLOPPY_DISK,
            SaveAs => icons::FLOPPY_DISK_BACK,
            Undo => icons::ARROW_U_UP_LEFT,
            Redo => icons::ARROW_U_UP_RIGHT,
            GizmoAll => icons::CUBE_FOCUS,
            GizmoMove => icons::ARROWS_OUT_CARDINAL,
            GizmoRotate => icons::ARROW_CLOCKWISE,
            GizmoScale => icons::ARROWS_OUT,
            GizmoSpace => icons::GLOBE,
            Snap => icons::MAGNET,
            TransferAttributes => icons::PAINT_ROLLER,
            PaintTerrain => icons::MOUNTAINS,
            PaintTexture => icons::PAINT_BRUSH,
            PaintFoliage => icons::PLANT,
            PaintInfoLayer => icons::STACK,
            PaintPlacement => icons::PERCENT,
            PlaceOnTerrain => icons::ARROW_LINE_DOWN,
            Duplicate => icons::COPY,
            Group => icons::FOLDER_PLUS,
            Wireframe => icons::GLOBE_HEMISPHERE_WEST,
            Collisions => icons::BOUNDING_BOX,
            Blender => icons::CUBE_TRANSPARENT,
            Hide => icons::EYE_SLASH,
            Lights => icons::LIGHTBULB,
            Script(_) => icons::SCROLL,
        }
    }

    /// Tastenkürzel, das dieselbe Aktion auslöst (für den Tooltip).
    pub fn command(&self) -> Option<Command> {
        Some(match self {
            New => Command::New,
            Open => Command::Open,
            Save => Command::Save,
            SaveAs => Command::SaveAs,
            Undo => Command::Undo,
            Redo => Command::Redo,
            GizmoAll => Command::GizmoAll,
            GizmoMove => Command::GizmoMove,
            GizmoRotate => Command::GizmoRotate,
            GizmoScale => Command::GizmoScale,
            Duplicate => Command::Duplicate,
            Hide => Command::Hide,
            _ => return None,
        })
    }

    pub fn gizmo_mode(&self) -> Option<GizmoMode> {
        match self {
            GizmoAll => Some(GizmoMode::All),
            GizmoMove => Some(GizmoMode::Translate),
            GizmoRotate => Some(GizmoMode::Rotate),
            GizmoScale => Some(GizmoMode::Scale),
            _ => None,
        }
    }

    /// Pinsel hinter dem Eintrag.
    pub fn brush_tab(&self) -> Option<crate::terrain_brush::BrushTab> {
        use crate::terrain_brush::BrushTab;
        match self {
            PaintTerrain => Some(BrushTab::Height),
            PaintTexture => Some(BrushTab::Texture),
            PaintFoliage => Some(BrushTab::Foliage),
            PaintInfoLayer => Some(BrushTab::Info),
            PaintPlacement => Some(BrushTab::Placement),
            _ => None,
        }
    }
}

/// Persistierte Werkzeugleiste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolbarConfig {
    pub visible: bool,
    pub items: Vec<ToolbarItem>,
    /// Stand der mitgelieferten Einträge ([`ADDED`]); fehlt in älteren Einstellungen.
    #[serde(default)]
    pub version: u32,
    /// Eigene Icons je Eintrag ([`ToolbarItem::key`] → [`crate::toolbar_icons`]-Verweis).
    pub icons: BTreeMap<String, String>,
}

/// Später hinzugekommene Einträge: ab welchem Stand, und hinter welchem Eintrag sie in vorhandene Leisten kommen.
const ADDED: [(u32, ToolbarItem, ToolbarItem); 1] = [(1, TransferAttributes, Snap)];
/// Stand 2: die Objekt- und Ansichtswerkzeuge, als eigene Gruppen am Ende.
const TOOLS: [ToolbarItem; 8] = [Separator, Duplicate, Group, PlaceOnTerrain, Separator, Wireframe, Collisions, Blender];
/// Stand 3: hinter welchem Eintrag sie in vorhandene Leisten kommen.
const ADDED_AFTER_TOOLS: [(u32, ToolbarItem, ToolbarItem); 2] = [(3, Hide, Group), (3, Lights, Collisions)];
const VERSION: u32 = 3;

/// Fügt `item` hinter `after` ein (ohne `after` am Ende), wenn es noch fehlt.
fn insert_after(items: &mut Vec<ToolbarItem>, item: &ToolbarItem, after: &ToolbarItem) {
    if !items.contains(item) {
        let at = items.iter().position(|i| i == after).map_or(items.len(), |i| i + 1);
        items.insert(at, item.clone());
    }
}

impl Default for ToolbarConfig {
    fn default() -> Self {
        let mut items = vec![
            New, Open, Save, SaveAs, Separator, Undo, Redo, Separator, GizmoAll, GizmoMove, GizmoRotate, GizmoScale,
            GizmoSpace, Snap, TransferAttributes, Separator, PaintTerrain, PaintTexture, PaintFoliage, PaintInfoLayer, PaintPlacement,
        ];
        items.extend(TOOLS);
        for (_, item, after) in &ADDED_AFTER_TOOLS {
            insert_after(&mut items, item, after);
        }
        Self { visible: true, items, version: VERSION, icons: BTreeMap::new() }
    }
}

impl ToolbarConfig {
    /// Ergänzt eine gespeicherte Leiste einmalig um neue Einträge. Danach wieder entfernte kommen nicht zurück, eine
    /// geleerte Leiste bleibt leer.
    pub fn add_new_items(&mut self) {
        if !self.items.is_empty() {
            for (version, item, after) in &ADDED {
                if self.version < *version {
                    insert_after(&mut self.items, item, after);
                }
            }
            if self.version < 2 && !TOOLS.iter().any(|i| *i != Separator && self.items.contains(i)) {
                self.items.extend(TOOLS);
            }
            for (version, item, after) in &ADDED_AFTER_TOOLS {
                if self.version < *version {
                    insert_after(&mut self.items, item, after);
                }
            }
        }
        self.version = self.version.max(VERSION);
    }

    /// Einträge, die noch nicht in der Leiste sind (Trenner ist immer verfügbar).
    pub fn available(&self) -> Vec<ToolbarItem> {
        std::iter::once(Separator).chain(ToolbarItem::ALL.into_iter().filter(|i| !self.items.contains(i))).collect()
    }

    /// Hängt `item` an; außer Trennern kommt jeder Eintrag höchstens einmal vor.
    pub fn add(&mut self, item: ToolbarItem) {
        if item == Separator || !self.items.contains(&item) {
            self.items.push(item);
        }
    }

    /// Verschiebt den Eintrag an `index` um `delta` Plätze (an den Rändern begrenzt).
    pub fn shift(&mut self, index: usize, delta: isize) {
        if index >= self.items.len() {
            return;
        }
        let to = index.saturating_add_signed(delta).min(self.items.len() - 1);
        let item = self.items.remove(index);
        self.items.insert(to, item);
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }
}

/// Zustand der App, aus dem sich aktiv/ausgegraut/ausgewählt ergibt.
#[derive(Clone, Debug, Default)]
pub struct ToolbarContext {
    pub loading: bool,
    pub has_map: bool,
    pub undo: Option<String>,
    pub redo: Option<String>,
    pub gizmo: GizmoSettings,
    /// Aktiver Pinsel-Reiter (Malmodus an).
    pub brush: Option<crate::terrain_brush::BrushTab>,
    pub has_selection: bool,
    /// „Attribute übertragen“ ist eingeschaltet.
    pub transfer: bool,
    pub wireframe: bool,
    pub supports_wireframe: bool,
    pub collisions: bool,
    pub lights: bool,
    /// Die ganze Auswahl ist ausgeblendet: der Button blendet ein.
    pub selection_hidden: bool,
}

impl ToolbarContext {
    pub fn enabled(&self, item: &ToolbarItem) -> bool {
        match item {
            Separator => true,
            New | Open => !self.loading,
            Save | SaveAs => self.has_map && !self.loading,
            Undo => self.undo.is_some(),
            Redo => self.redo.is_some(),
            GizmoAll | GizmoMove | GizmoRotate | GizmoScale | GizmoSpace | Snap => self.has_map,
            PaintTerrain | PaintTexture | PaintFoliage | PaintInfoLayer | PaintPlacement => self.has_map && !self.loading,
            TransferAttributes => self.has_map && (self.has_selection || self.transfer),
            PlaceOnTerrain | Duplicate | Group | Hide => self.has_map && self.has_selection && !self.loading,
            Wireframe => self.has_map && self.supports_wireframe,
            Collisions | Lights => self.has_map,
            Blender | Script(_) => self.has_map && !self.loading,
        }
    }

    pub fn selected(&self, item: &ToolbarItem) -> bool {
        match item {
            Snap => self.gizmo.snap.enabled,
            TransferAttributes => self.transfer,
            Wireframe => self.wireframe,
            Collisions => self.collisions,
            Lights => self.lights,
            _ if item.brush_tab().is_some() => item.brush_tab() == self.brush,
            _ => item.gizmo_mode().is_some_and(|m| m == self.gizmo.mode),
        }
    }

    fn tooltip(&self, item: &ToolbarItem, keys: &Keybinds) -> String {
        let mut text = match item {
            Undo => self.undo.as_ref().map_or_else(|| "Rückgängig".into(), |l| format!("Rückgängig: {l}")),
            Redo => self.redo.as_ref().map_or_else(|| "Wiederholen".into(), |l| format!("Wiederholen: {l}")),
            GizmoSpace => match self.gizmo.space {
                GizmoSpace::Local => "Achsen: Objekt (klicken für Welt)".into(),
                GizmoSpace::World => "Achsen: Welt (klicken für Objekt)".into(),
            },
            Snap => format!(
                "Raster: {} m · {}° · {} (Schritte unter Einstellungen → Navigation)",
                crate::gizmo::fmt_num(self.gizmo.snap.translate),
                crate::gizmo::fmt_num(self.gizmo.snap.rotate_deg),
                crate::gizmo::fmt_num(self.gizmo.snap.scale),
            ),
            TransferAttributes if self.transfer => "Attribute übertragen: Ziele anklicken, Esc beendet".into(),
            TransferAttributes => "Attribute des ausgewählten Objekts auf andere übertragen".into(),
            Hide if self.selection_hidden => return "Auswahl einblenden".into(),
            Hide => "Auswahl ausblenden".into(),
            Blender if self.has_selection => "Auswahl in Blender öffnen".into(),
            Blender => "Ganze Szene in Blender öffnen".into(),
            _ => item.label().into(),
        };
        if let Some(c) = item.command() {
            text += &format!(" ({})", keys.text(c));
        }
        text
    }

    fn disabled_tooltip(&self, item: &ToolbarItem) -> String {
        let why = if self.loading {
            "Map wird geladen"
        } else if matches!(item, PlaceOnTerrain | Duplicate | Group | Hide) && self.has_map {
            "zuerst ein Objekt auswählen"
        } else if *item == Wireframe && self.has_map {
            "GPU unterstützt kein Drahtgitter"
        } else if matches!(item, Undo | Redo) && self.has_map {
            "nichts zu tun"
        } else if *item == TransferAttributes && self.has_map {
            "zuerst die Quelle auswählen"
        } else {
            "keine Map geöffnet"
        };
        format!("{} – {why}", item.label())
    }
}

/// Zeichnet die Leiste und gibt den angeklickten Eintrag zurück.
pub fn show(ui: &mut egui::Ui, config: &ToolbarConfig, ctx: &ToolbarContext, keys: &Keybinds, scripts: &[ScriptEntry], images: &mut IconCache) -> Option<ToolbarItem> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for item in &config.items {
            if *item == Separator {
                ui.add_space(3.0);
                ui.separator();
                ui.add_space(3.0);
                continue;
            }
            let script = match item {
                Script(key) => scripts.iter().find(|s| s.key == *key),
                _ => None,
            };
            let missing = matches!(item, Script(_)) && script.is_none();
            let icon = match (item, ctx.gizmo.space) {
                (GizmoSpace, GizmoSpace::Local) if !config.icons.contains_key(&item.key()) => Icon::Glyph(icons::CUBE),
                (Hide, _) if ctx.selection_hidden && !config.icons.contains_key(&item.key()) => Icon::Glyph(icons::EYE),
                _ => images.resolve(ui.ctx(), config, item),
            };
            let selected = ctx.selected(item);
            let button = match &icon {
                Icon::Glyph(glyph) => egui::Button::selectable(selected, RichText::new(*glyph).size(17.0)),
                Icon::Image(texture) => egui::Button::selectable(selected, egui::Image::new(texture).fit_to_exact_size(egui::vec2(18.0, 18.0))),
            };
            let tooltip = match script {
                Some(s) if s.script.description.is_empty() => s.script.name.clone(),
                Some(s) => format!("{}\n{}", s.script.name, s.script.description),
                None => ctx.tooltip(item, keys),
            };
            let disabled = if missing { format!("Skript nicht gefunden: {}", item.key()) } else { ctx.disabled_tooltip(item) };
            let response = ui
                .add_enabled(ctx.enabled(item) && !missing, button.min_size(egui::vec2(26.0, 24.0)))
                .on_hover_text(tooltip)
                .on_disabled_hover_text(disabled);
            if response.clicked() {
                clicked = Some(item.clone());
            }
        }
    });
    clicked
}

/// Anwendung eines Gizmo-Eintrags auf die Einstellungen. `true`, wenn sich etwas geändert hat.
pub fn apply_gizmo(item: &ToolbarItem, g: &mut GizmoSettings) -> bool {
    let before = *g;
    match item {
        GizmoSpace => {
            g.space = match g.space {
                crate::gizmo::GizmoSpace::Local => crate::gizmo::GizmoSpace::World,
                crate::gizmo::GizmoSpace::World => crate::gizmo::GizmoSpace::Local,
            }
        }
        Snap => g.snap.enabled = !g.snap.enabled,
        _ => {
            if let Some(m) = item.gizmo_mode() {
                g.mode = m;
            }
        }
    }
    *g != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bar_contains_every_item_once() {
        let c = ToolbarConfig::default();
        for item in ToolbarItem::ALL {
            assert_eq!(c.items.iter().filter(|i| **i == item).count(), 1, "{item:?}");
        }
        assert_eq!(c.available(), vec![Separator]);
    }

    #[test]
    fn saved_bars_get_new_items_once() {
        // Leiste aus einer Version ohne `version` und ohne den neuen Eintrag
        let mut c: ToolbarConfig = ron::from_str("(visible: true, items: [Open, Snap, Save])").unwrap();
        c.add_new_items();
        assert_eq!(c.items[..4], [Open, Snap, TransferAttributes, Save]);
        assert_eq!(c.items[4..], [Separator, Duplicate, Group, Hide, PlaceOnTerrain, Separator, Wireframe, Collisions, Lights, Blender]);
        c.items.truncate(4);
        c.remove(2);
        let mut c: ToolbarConfig = ron::from_str(&ron::to_string(&c).unwrap()).unwrap();
        c.add_new_items();
        assert_eq!(c.items, [Open, Snap, Save], "vom Nutzer entfernt");
        let mut c: ToolbarConfig = ron::from_str("(items: [Save])").unwrap();
        c.add_new_items();
        assert_eq!(c.items[..2], [Save, TransferAttributes]);
        let mut c: ToolbarConfig = ron::from_str("(items: [])").unwrap();
        c.add_new_items();
        assert!(c.items.is_empty());
    }

    #[test]
    fn transfer_needs_a_source_and_stays_switchable() {
        let mut ctx = ToolbarContext { has_map: true, ..Default::default() };
        assert!(!ctx.enabled(&TransferAttributes));
        ctx.has_selection = true;
        assert!(ctx.enabled(&TransferAttributes) && !ctx.selected(&TransferAttributes));
        (ctx.has_selection, ctx.transfer) = (false, true);
        assert!(ctx.enabled(&TransferAttributes) && ctx.selected(&TransferAttributes));
    }

    #[test]
    fn customizing_adds_moves_and_removes() {
        let mut c = ToolbarConfig { items: vec![Open, Save], ..Default::default() };
        c.add(Save);
        c.add(Separator);
        c.add(Separator);
        c.add(Undo);
        assert_eq!(c.items, [Open, Save, Separator, Separator, Undo]);
        assert!(!c.available().contains(&Save) && c.available().contains(&Redo));
        c.shift(4, -10);
        assert_eq!(c.items, [Undo, Open, Save, Separator, Separator]);
        c.shift(0, 1);
        assert_eq!(c.items, [Open, Undo, Save, Separator, Separator]);
        c.shift(1, 10);
        assert_eq!(c.items, [Open, Save, Separator, Separator, Undo]);
        c.remove(2);
        c.remove(99);
        assert_eq!(c.items, [Open, Save, Separator, Undo]);
    }

    #[test]
    fn impossible_entries_are_disabled() {
        let mut ctx = ToolbarContext::default();
        assert!(ctx.enabled(&New) && ctx.enabled(&Open));
        for item in [Save, SaveAs, Undo, Redo, GizmoMove, Snap, PaintTerrain, Duplicate, Blender] {
            assert!(!ctx.enabled(&item), "{item:?} ohne Map");
        }
        ctx.has_map = true;
        assert!(ctx.enabled(&Save) && ctx.enabled(&GizmoRotate) && !ctx.enabled(&Undo));
        ctx.undo = Some("Löschen".into());
        assert!(ctx.enabled(&Undo) && !ctx.enabled(&Redo));
        assert!(ctx.enabled(&PaintTerrain) && ctx.enabled(&PaintFoliage), "Pinsel mit Map");
        assert!(ctx.enabled(&PaintPlacement));
        ctx.brush = Some(crate::terrain_brush::BrushTab::Foliage);
        assert!(ctx.selected(&PaintFoliage) && !ctx.selected(&PaintTerrain));
        ctx.loading = true;
        assert!(!ctx.enabled(&Open) && !ctx.enabled(&Save) && !ctx.enabled(&New));
    }

    #[test]
    fn gizmo_entries_switch_mode_space_and_snap() {
        let mut g = GizmoSettings::default();
        let ctx = |g: GizmoSettings| ToolbarContext { has_map: true, gizmo: g, ..Default::default() };
        assert!(ctx(g).selected(&GizmoAll));
        assert!(apply_gizmo(&GizmoRotate, &mut g));
        assert!(ctx(g).selected(&GizmoRotate) && !ctx(g).selected(&GizmoAll));
        assert!(!apply_gizmo(&GizmoRotate, &mut g), "gleicher Modus = keine Änderung");
        assert!(apply_gizmo(&GizmoSpace, &mut g));
        assert_eq!(g.space, crate::gizmo::GizmoSpace::World);
        assert!(apply_gizmo(&Snap, &mut g) && ctx(g).selected(&Snap));
    }

    #[test]
    fn clicking_a_rendered_button_reports_its_item_and_disabled_ones_stay_silent() {
        let egui_ctx = egui::Context::default();
        let keys = Keybinds::default();
        let tctx = ToolbarContext::default();
        let config = ToolbarConfig { items: vec![Open, Save], ..Default::default() };
        let run = |events: Vec<egui::Event>| {
            let (mut result, mut bar) = (None, egui::Rect::NOTHING);
            let _ = egui_ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                result = show(ui, &config, &tctx, &keys, &[], &mut IconCache::default());
                bar = ui.min_rect();
            });
            (result, bar)
        };
        let (none, bar) = run(vec![]);
        assert_eq!(none, None);
        let click = |p: egui::Pos2| {
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
                egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
            ]
        };
        let y = bar.center().y;
        // zwei gleich breite Buttons: linkes und rechtes Viertel der Leiste
        let (first, second) = (egui::pos2(bar.left() + bar.width() * 0.25, y), egui::pos2(bar.left() + bar.width() * 0.75, y));
        assert_eq!(run(click(first)).0, Some(Open));
        assert_eq!(run(click(second)).0, None, "Speichern ohne Map ist ausgegraut");
    }

    #[test]
    fn pinned_scripts_and_icons_survive_the_config_file() {
        let mut c = ToolbarConfig::default();
        c.add(Script("std:Splines/Parallel Spline".into()));
        c.add(Script("std:Splines/Parallel Spline".into()));
        c.icons.insert("std:Splines/Parallel Spline".into(), "file:zaun.png".into());
        let back: ToolbarConfig = ron::from_str(&ron::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        assert_eq!(back.items.iter().filter(|i| matches!(i, Script(_))).count(), 1);
    }

    #[test]
    fn hide_and_lights_join_saved_bars_next_to_their_neighbours() {
        let mut c: ToolbarConfig = ron::from_str("(items: [Group, PlaceOnTerrain, Collisions, Blender], version: 2)").unwrap();
        c.add_new_items();
        assert_eq!(c.items, [Group, Hide, PlaceOnTerrain, Collisions, Lights, Blender]);
    }

    #[test]
    fn object_tools_need_a_selection() {
        let mut ctx = ToolbarContext { has_map: true, ..Default::default() };
        assert!(!ctx.enabled(&Duplicate) && !ctx.enabled(&Group) && !ctx.enabled(&PlaceOnTerrain));
        assert!(ctx.enabled(&Blender) && ctx.enabled(&Collisions) && !ctx.enabled(&Wireframe));
        (ctx.has_selection, ctx.supports_wireframe, ctx.wireframe) = (true, true, true);
        assert!(ctx.enabled(&Duplicate) && ctx.enabled(&Group) && ctx.enabled(&PlaceOnTerrain));
        assert!(ctx.enabled(&Wireframe) && ctx.selected(&Wireframe) && !ctx.selected(&Collisions));
    }
}
