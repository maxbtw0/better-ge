//! Werkzeugleiste unter der Menüleiste. Inhalt und Reihenfolge sind in den Einstellungen frei wählbar;
//! Einträge, die gerade nicht möglich sind, werden ausgegraut.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use serde::{Deserialize, Serialize};

use crate::gizmo::{GizmoMode, GizmoSettings, GizmoSpace};
use crate::keybinds::{Command, Keybinds};

/// Ein Eintrag der Werkzeugleiste.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
}

use ToolbarItem::*;

impl ToolbarItem {
    /// Alle Einträge außer dem Trenner (der beliebig oft vorkommen darf).
    pub const ALL: [ToolbarItem; 18] = [
        New, Open, Save, SaveAs, Undo, Redo, GizmoAll, GizmoMove, GizmoRotate, GizmoScale, GizmoSpace, Snap, TransferAttributes, PaintTerrain,
        PaintTexture, PaintFoliage, PaintInfoLayer, PaintPlacement,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Separator => "Trenner",
            New => "Neue Map",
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
        }
    }

    pub fn icon(self) -> &'static str {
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
        }
    }

    /// Tastenkürzel, das dieselbe Aktion auslöst (für den Tooltip).
    pub fn command(self) -> Option<Command> {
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
            _ => return None,
        })
    }

    pub fn gizmo_mode(self) -> Option<GizmoMode> {
        match self {
            GizmoAll => Some(GizmoMode::All),
            GizmoMove => Some(GizmoMode::Translate),
            GizmoRotate => Some(GizmoMode::Rotate),
            GizmoScale => Some(GizmoMode::Scale),
            _ => None,
        }
    }

    /// Reiter des Pinsel-Fensters (`None`: kein Pinsel bzw. noch nicht umgesetzt).
    pub fn brush_tab(self) -> Option<crate::terrain_brush::BrushTab> {
        use crate::terrain_brush::BrushTab;
        match self {
            PaintTerrain => Some(BrushTab::Height),
            PaintTexture => Some(BrushTab::Texture),
            PaintFoliage => Some(BrushTab::Foliage),
            PaintInfoLayer => Some(BrushTab::Info),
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
}

/// Später hinzugekommene Einträge: ab welchem Stand, und hinter welchem Eintrag sie in vorhandene Leisten kommen.
const ADDED: [(u32, ToolbarItem, ToolbarItem); 1] = [(1, TransferAttributes, Snap)];
const VERSION: u32 = 1;

impl Default for ToolbarConfig {
    fn default() -> Self {
        Self {
            visible: true,
            items: vec![
                New, Open, Save, SaveAs, Separator, Undo, Redo, Separator, GizmoAll, GizmoMove, GizmoRotate, GizmoScale,
                GizmoSpace, Snap, TransferAttributes, Separator, PaintTerrain, PaintTexture, PaintFoliage, PaintInfoLayer, PaintPlacement,
            ],
            version: VERSION,
        }
    }
}

impl ToolbarConfig {
    /// Ergänzt eine gespeicherte Leiste einmalig um neue Einträge. Danach wieder entfernte kommen nicht zurück, eine
    /// geleerte Leiste bleibt leer.
    pub fn add_new_items(&mut self) {
        for (version, item, after) in ADDED {
            if self.version < version && !self.items.is_empty() && !self.items.contains(&item) {
                let at = self.items.iter().position(|&i| i == after).map_or(self.items.len(), |i| i + 1);
                self.items.insert(at, item);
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
}

impl ToolbarContext {
    pub fn enabled(&self, item: ToolbarItem) -> bool {
        match item {
            Separator => true,
            New | Open => !self.loading,
            Save | SaveAs => self.has_map && !self.loading,
            Undo => self.undo.is_some(),
            Redo => self.redo.is_some(),
            GizmoAll | GizmoMove | GizmoRotate | GizmoScale | GizmoSpace | Snap => self.has_map,
            PaintTerrain | PaintTexture | PaintFoliage | PaintInfoLayer => self.has_map && !self.loading,
            TransferAttributes => self.has_map && (self.has_selection || self.transfer),
            PaintPlacement => false,
        }
    }

    pub fn selected(&self, item: ToolbarItem) -> bool {
        match item {
            Snap => self.gizmo.snap.enabled,
            TransferAttributes => self.transfer,
            _ if item.brush_tab().is_some() => item.brush_tab() == self.brush,
            _ => item.gizmo_mode().is_some_and(|m| m == self.gizmo.mode),
        }
    }

    fn tooltip(&self, item: ToolbarItem, keys: &Keybinds) -> String {
        let mut text = match item {
            Undo => self.undo.as_ref().map_or_else(|| "Rückgängig".into(), |l| format!("Rückgängig: {l}")),
            Redo => self.redo.as_ref().map_or_else(|| "Wiederholen".into(), |l| format!("Wiederholen: {l}")),
            GizmoSpace => match self.gizmo.space {
                GizmoSpace::Local => "Achsen: Objekt (klicken für Welt)".into(),
                GizmoSpace::World => "Achsen: Welt (klicken für Objekt)".into(),
            },
            Snap => format!(
                "Raster: {} m · {}° · {} (Schritte unter Ansicht → Gizmo)",
                crate::gizmo::fmt_num(self.gizmo.snap.translate),
                crate::gizmo::fmt_num(self.gizmo.snap.rotate_deg),
                crate::gizmo::fmt_num(self.gizmo.snap.scale),
            ),
            TransferAttributes if self.transfer => "Attribute übertragen: Ziele anklicken, Esc beendet".into(),
            TransferAttributes => "Attribute des ausgewählten Objekts auf andere übertragen".into(),
            _ => item.label().into(),
        };
        if let Some(c) = item.command() {
            text += &format!(" ({})", keys.text(c));
        }
        text
    }

    fn disabled_tooltip(&self, item: ToolbarItem) -> String {
        let why = if item == PaintPlacement {
            "kommt später"
        } else if self.loading {
            "Map wird geladen"
        } else if matches!(item, Undo | Redo) && self.has_map {
            "nichts zu tun"
        } else if item == TransferAttributes && self.has_map {
            "zuerst die Quelle auswählen"
        } else {
            "keine Map geöffnet"
        };
        format!("{} – {why}", item.label())
    }
}

/// Zeichnet die Leiste und gibt den angeklickten Eintrag zurück.
pub fn show(ui: &mut egui::Ui, items: &[ToolbarItem], ctx: &ToolbarContext, keys: &Keybinds) -> Option<ToolbarItem> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for &item in items {
            if item == Separator {
                ui.add_space(3.0);
                ui.separator();
                ui.add_space(3.0);
                continue;
            }
            let icon = match (item, ctx.gizmo.space) {
                (GizmoSpace, GizmoSpace::Local) => icons::CUBE,
                _ => item.icon(),
            };
            let button = egui::Button::selectable(ctx.selected(item), RichText::new(icon).size(17.0)).min_size(egui::vec2(26.0, 24.0));
            let response = ui
                .add_enabled(ctx.enabled(item), button)
                .on_hover_text(ctx.tooltip(item, keys))
                .on_disabled_hover_text(ctx.disabled_tooltip(item));
            if response.clicked() {
                clicked = Some(item);
            }
        }
    });
    clicked
}

/// Anwendung eines Gizmo-Eintrags auf die Einstellungen. `true`, wenn sich etwas geändert hat.
pub fn apply_gizmo(item: ToolbarItem, g: &mut GizmoSettings) -> bool {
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
            assert_eq!(c.items.iter().filter(|&&i| i == item).count(), 1, "{item:?}");
        }
        assert_eq!(c.available(), vec![Separator]);
    }

    #[test]
    fn saved_bars_get_new_items_once() {
        // Leiste aus einer Version ohne `version` und ohne den neuen Eintrag
        let mut c: ToolbarConfig = ron::from_str("(visible: true, items: [Open, Snap, Save])").unwrap();
        c.add_new_items();
        assert_eq!(c.items, [Open, Snap, TransferAttributes, Save]);
        c.remove(2);
        let mut c: ToolbarConfig = ron::from_str(&ron::to_string(&c).unwrap()).unwrap();
        c.add_new_items();
        assert_eq!(c.items, [Open, Snap, Save], "vom Nutzer entfernt");
        let mut c: ToolbarConfig = ron::from_str("(items: [Save])").unwrap();
        c.add_new_items();
        assert_eq!(c.items, [Save, TransferAttributes]);
        let mut c: ToolbarConfig = ron::from_str("(items: [])").unwrap();
        c.add_new_items();
        assert!(c.items.is_empty());
    }

    #[test]
    fn transfer_needs_a_source_and_stays_switchable() {
        let mut ctx = ToolbarContext { has_map: true, ..Default::default() };
        assert!(!ctx.enabled(TransferAttributes));
        ctx.has_selection = true;
        assert!(ctx.enabled(TransferAttributes) && !ctx.selected(TransferAttributes));
        (ctx.has_selection, ctx.transfer) = (false, true);
        assert!(ctx.enabled(TransferAttributes) && ctx.selected(TransferAttributes));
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
        assert!(ctx.enabled(New) && ctx.enabled(Open));
        for item in [Save, SaveAs, Undo, Redo, GizmoMove, Snap, PaintTerrain] {
            assert!(!ctx.enabled(item), "{item:?} ohne Map");
        }
        ctx.has_map = true;
        assert!(ctx.enabled(Save) && ctx.enabled(GizmoRotate) && !ctx.enabled(Undo));
        ctx.undo = Some("Löschen".into());
        assert!(ctx.enabled(Undo) && !ctx.enabled(Redo));
        assert!(ctx.enabled(PaintTerrain) && ctx.enabled(PaintFoliage), "Pinsel mit Map");
        assert!(!ctx.enabled(PaintPlacement), "Prozedurale Platzierung folgt später");
        ctx.brush = Some(crate::terrain_brush::BrushTab::Foliage);
        assert!(ctx.selected(PaintFoliage) && !ctx.selected(PaintTerrain));
        ctx.loading = true;
        assert!(!ctx.enabled(Open) && !ctx.enabled(Save) && !ctx.enabled(New));
    }

    #[test]
    fn gizmo_entries_switch_mode_space_and_snap() {
        let mut g = GizmoSettings::default();
        let ctx = |g: GizmoSettings| ToolbarContext { has_map: true, gizmo: g, ..Default::default() };
        assert!(ctx(g).selected(GizmoAll));
        assert!(apply_gizmo(GizmoRotate, &mut g));
        assert!(ctx(g).selected(GizmoRotate) && !ctx(g).selected(GizmoAll));
        assert!(!apply_gizmo(GizmoRotate, &mut g), "gleicher Modus = keine Änderung");
        assert!(apply_gizmo(GizmoSpace, &mut g));
        assert_eq!(g.space, crate::gizmo::GizmoSpace::World);
        assert!(apply_gizmo(Snap, &mut g) && ctx(g).selected(Snap));
    }

    #[test]
    fn clicking_a_rendered_button_reports_its_item_and_disabled_ones_stay_silent() {
        let egui_ctx = egui::Context::default();
        let keys = Keybinds::default();
        let tctx = ToolbarContext::default();
        let items = [Open, Save];
        let run = |events: Vec<egui::Event>| {
            let (mut result, mut bar) = (None, egui::Rect::NOTHING);
            let _ = egui_ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                result = show(ui, &items, &tctx, &keys);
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
}
