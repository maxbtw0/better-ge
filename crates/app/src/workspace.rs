//! Fenster (Tabs), Dock-Layouts und Workspace-Presets.

use eframe::egui;
use egui_dock::{DockState, NodeIndex};
use egui_phosphor::regular as icons;
use serde::{Deserialize, Serialize};

use crate::APP_NAME;

/// Ein andockbares Editor-Fenster. Jedes existiert höchstens einmal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tab {
    Viewport,
    Scenegraph,
    Console,
    Attributes,
    Material,
    /// Werkzeug-Fenster (nicht Teil der Workspace-Presets).
    FieldToolkit,
    /// Terrain-Pinsel (Höhe, Textur, Foliage, Info, Mesh).
    TerrainBrushes,
    PythonConsole,
    /// Alle Materialien der I3D (Übersicht zum Material-Fenster).
    MaterialList,
    /// Gebäude-XML: Animated Objects, Areas, Füllstände.
    PlaceableToolkit,
    /// Bodentexturen des Terrains (Layer, CombinedLayer, Weight-Maps).
    GroundTextures,
    /// Foliage-Layer (FoliageMultiLayer, FoliageTypes, Density Maps).
    FoliageLayers,
}

/// Kategorie im Menü „Fenster“ (Standardfenster haben keine).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCategory {
    Map,
    Vehicle,
    Building,
}

impl WindowCategory {
    pub const ALL: [WindowCategory; 3] = [WindowCategory::Map, WindowCategory::Vehicle, WindowCategory::Building];

    pub fn label(self) -> &'static str {
        match self {
            WindowCategory::Map => "Map",
            WindowCategory::Vehicle => "Fahrzeug",
            WindowCategory::Building => "Gebäude",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            WindowCategory::Map => icons::MAP_TRIFOLD,
            WindowCategory::Vehicle => icons::TRACTOR,
            WindowCategory::Building => icons::WAREHOUSE,
        }
    }

    /// Fenster dieser Kategorie in Menüreihenfolge.
    pub fn tabs(self) -> Vec<Tab> {
        Tab::MENU.into_iter().filter(|t| t.category() == Some(self)).collect()
    }
}

impl Tab {
    /// Tabs der Workspace-Presets.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: [Tab; 5] = [Tab::Viewport, Tab::Scenegraph, Tab::Attributes, Tab::Material, Tab::Console];
    /// Einträge im Menü „Fenster“ (Presets + Werkzeug-Fenster wie das Field Toolkit).
    pub const MENU: [Tab; 12] = [
        Tab::Viewport, Tab::Scenegraph, Tab::Attributes, Tab::Material, Tab::MaterialList, Tab::Console, Tab::PythonConsole, Tab::FieldToolkit,
        Tab::TerrainBrushes, Tab::GroundTextures, Tab::FoliageLayers, Tab::PlaceableToolkit,
    ];

    /// Kategorie im Menü „Fenster“ (`None` = Standardfenster oben im Menü).
    pub fn category(self) -> Option<WindowCategory> {
        match self {
            Tab::FieldToolkit | Tab::TerrainBrushes | Tab::GroundTextures | Tab::FoliageLayers => Some(WindowCategory::Map),
            Tab::PlaceableToolkit => Some(WindowCategory::Building),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Viewport => "Viewport",
            Tab::Scenegraph => "Scenegraph",
            Tab::Console => "Log",
            Tab::PythonConsole => "Python-Konsole",
            Tab::Attributes => "Attributes",
            Tab::Material => "Material",
            Tab::MaterialList => "Materialliste",
            Tab::FieldToolkit => "Field Toolkit",
            Tab::PlaceableToolkit => "Placeable Toolkit",
            Tab::TerrainBrushes => "Terrain Brushes",
            Tab::GroundTextures => "Ground Textures",
            Tab::FoliageLayers => "Foliage Layers",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Tab::Viewport => icons::CUBE,
            Tab::Scenegraph => icons::TREE_STRUCTURE,
            Tab::Console => icons::LIST_BULLETS,
            Tab::PythonConsole => icons::TERMINAL_WINDOW,
            Tab::Attributes => icons::SLIDERS,
            Tab::Material => icons::PALETTE,
            Tab::MaterialList => icons::SWATCHES,
            Tab::FieldToolkit => icons::PLANT,
            Tab::PlaceableToolkit => icons::BARN,
            Tab::TerrainBrushes => icons::PAINT_BRUSH,
            Tab::GroundTextures => icons::STACK,
            Tab::FoliageLayers => icons::FLOWER_TULIP,
        }
    }

    /// Größe, mit der das Fenster beim Öffnen frei (als eigenes OS-Fenster, mittig) erscheint; `None` = andocken.
    pub fn floating_size(self) -> Option<[f32; 2]> {
        match self {
            Tab::GroundTextures | Tab::FoliageLayers => Some([1040.0, 680.0]),
            _ => None,
        }
    }

    pub fn label(self) -> String {
        format!("{} {}", self.icon(), self.title())
    }
}

/// Ein in ein eigenes OS-Fenster herausgelöster Dock-Bereich.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OsWindowLayout {
    pub id: u64,
    pub dock: DockState<Tab>,
    /// Äußere Fensterposition (Bildschirm-Punkte), falls bekannt.
    pub pos: Option<[f32; 2]>,
    pub size: [f32; 2],
    /// Knoten im Hauptfenster, aus dem der Tab gelöst wurde (Ziel beim Wiederandocken).
    #[serde(default)]
    pub origin_node: Option<usize>,
}

impl OsWindowLayout {
    pub fn viewport_id(&self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("bettereditor-os-window", self.id))
    }

    pub fn title(&self) -> String {
        let names: Vec<&str> = self.dock.iter_all_tabs().map(|(_, t)| t.title()).collect();
        format!("{} – {APP_NAME}", names.join(", "))
    }
}

/// Vollständiges Fenster-Layout eines Workspaces.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub dock: DockState<Tab>,
    #[serde(default)]
    pub os_windows: Vec<OsWindowLayout>,
}

/// Mitgelieferte Presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Map,
    Vehicle,
}

impl Preset {
    pub const ALL: [Preset; 2] = [Preset::Map, Preset::Vehicle];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Map => "Map",
            Preset::Vehicle => "Fahrzeug",
        }
    }

    pub fn layout(self) -> WorkspaceLayout {
        let dock = match self {
            // Wie der GIANTS Editor: Scenegraph links, Viewport mittig, Attribute rechts, Log unten.
            Preset::Map => {
                let mut d = DockState::new(vec![Tab::Viewport]);
                let s = d.main_surface_mut();
                let [top, _console] = s.split_below(NodeIndex::root(), 0.76, vec![Tab::Console]);
                let [center, _left] = s.split_left(top, 0.17, vec![Tab::Scenegraph]);
                let [_view, _right] = s.split_right(center, 0.76, vec![Tab::Attributes, Tab::Material]);
                d
            }
            // Fahrzeug: großer Viewport, rechts Scenegraph über Attributen, Log klein unter dem Viewport.
            Preset::Vehicle => {
                let mut d = DockState::new(vec![Tab::Viewport]);
                let s = d.main_surface_mut();
                let [left, _right] = s.split_right(NodeIndex::root(), 0.74, vec![Tab::Scenegraph]);
                let [_view, _console] = s.split_below(left, 0.84, vec![Tab::Console]);
                let right = NodeIndex::root().right();
                let [_sg, _attr] = s.split_below(right, 0.45, vec![Tab::Attributes, Tab::Material]);
                d
            }
        };
        WorkspaceLayout { dock: with_german_translations(dock), os_windows: Vec::new() }
    }
}

/// Deutsche Texte für die egui_dock-Kontextmenüs.
pub fn with_german_translations(mut dock: DockState<Tab>) -> DockState<Tab> {
    let t = &mut dock.translations;
    t.tab_context_menu.close_button = "Schließen".into();
    t.tab_context_menu.eject_button = "Als schwebendes Fenster lösen".into();
    t.leaf.close_button_disabled_tooltip = "Enthält Fenster, die nicht geschlossen werden können".into();
    t.leaf.close_all_button = "Alle schließen".into();
    t.leaf.minimize_button = "Minimieren".into();
    dock
}

/// Wo ein Tab gerade liegt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabLocation {
    Main,
    OsWindow(u64),
}

impl WorkspaceLayout {
    pub fn locate(&self, tab: Tab) -> Option<TabLocation> {
        if self.dock.find_tab(&tab).is_some() {
            return Some(TabLocation::Main);
        }
        self.os_windows.iter().find(|w| w.dock.find_tab(&tab).is_some()).map(|w| TabLocation::OsWindow(w.id))
    }

    pub fn is_open(&self, tab: Tab) -> bool {
        self.locate(tab).is_some()
    }

    /// Alle offenen Tabs (Hauptfenster + OS-Fenster).
    #[cfg(test)]
    pub fn open_tabs(&self) -> Vec<Tab> {
        let mut v: Vec<Tab> = self.dock.iter_all_tabs().map(|(_, t)| *t).collect();
        for w in &self.os_windows {
            v.extend(w.dock.iter_all_tabs().map(|(_, t)| *t));
        }
        v
    }

    /// Öffnet einen Tab (im fokussierten Bereich) oder fokussiert ihn, wenn er schon offen ist.
    pub fn open_or_focus(&mut self, tab: Tab) {
        if let Some(path) = self.dock.find_tab(&tab) {
            let _ = self.dock.set_active_tab(path);
            self.dock.set_focused_node_and_surface(path.node_path());
            return;
        }
        for w in &mut self.os_windows {
            if let Some(path) = w.dock.find_tab(&tab) {
                let _ = w.dock.set_active_tab(path);
                return;
            }
        }
        if self.dock.main_surface().is_empty() {
            self.dock = with_german_translations(DockState::new(vec![tab]));
        } else {
            self.dock.push_to_focused_leaf(tab);
        }
    }

    /// Holt das Material-Fenster nach vorne, ohne dabei die Materialliste zu verdecken. `open`: notfalls öffnen.
    pub fn reveal_material(&mut self, open: bool) {
        let list = self.dock.find_tab(&Tab::MaterialList).map(|p| p.node_path());
        match self.dock.find_tab(&Tab::Material) {
            Some(path) if open || list != Some(path.node_path()) => {
                let _ = self.dock.set_active_tab(path);
            }
            None if open => self.open_or_focus(Tab::Material),
            _ => {}
        }
    }

    /// Öffnet die Materialliste beim Log (breiter Bereich unten), sonst wie jedes Fenster.
    pub fn open_material_list(&mut self) {
        if !self.is_open(Tab::MaterialList) {
            if let Some(path) = self.dock.find_tab(&Tab::Console) {
                self.dock.set_focused_node_and_surface(path.node_path());
            }
        }
        self.open_or_focus(Tab::MaterialList);
    }

    /// Schließt einen Tab, egal wo er liegt.
    pub fn close(&mut self, tab: Tab) {
        if let Some(path) = self.dock.find_tab(&tab) {
            self.dock.remove_tab(path);
        }
        for w in &mut self.os_windows {
            if let Some(path) = w.dock.find_tab(&tab) {
                w.dock.remove_tab(path);
            }
        }
        self.os_windows.retain(|w| w.dock.iter_all_tabs().next().is_some());
    }

    pub fn toggle(&mut self, tab: Tab) {
        if self.is_open(tab) {
            self.close(tab);
        } else if tab == Tab::MaterialList {
            self.open_material_list();
        } else {
            self.open_or_focus(tab);
        }
    }

    /// Öffnet einen Tab in einem neuen, freien OS-Fenster (`pos` = linke obere Ecke in Bildschirmkoordinaten).
    /// Ist er schon offen, wird er nur nach vorne geholt.
    pub fn open_floating(&mut self, tab: Tab, size: [f32; 2], pos: Option<[f32; 2]>) -> Option<u64> {
        if self.is_open(tab) {
            self.open_or_focus(tab);
            return None;
        }
        let id = self.os_windows.iter().map(|w| w.id).max().map_or(1, |m| m + 1);
        self.os_windows.push(OsWindowLayout { id, dock: with_german_translations(DockState::new(vec![tab])), pos, size, origin_node: None });
        Some(id)
    }

    /// Löst einen Tab aus dem Hauptfenster in ein neues OS-Fenster.
    pub fn pop_out(&mut self, tab: Tab, size: [f32; 2]) -> Option<u64> {
        let path = self.dock.find_tab(&tab)?;
        // Knotenindizes sind nur stabil, solange der Bereich weiterbesteht (egui_dock entfernt leere
        // Bereiche und ordnet den Baum um) – daher nur merken, wenn weitere Tabs darin bleiben.
        let leaf_survives = self.dock.leaf(path.node_path()).is_ok_and(|l| l.tabs().len() > 1);
        let origin_node = (path.surface == egui_dock::SurfaceIndex::main() && leaf_survives).then_some(path.node.0);
        self.dock.remove_tab(path)?;
        let id = self.os_windows.iter().map(|w| w.id).max().map_or(1, |m| m + 1);
        self.os_windows.push(OsWindowLayout {
            id,
            dock: with_german_translations(DockState::new(vec![tab])),
            pos: None,
            size,
            origin_node,
        });
        Some(id)
    }

    /// Dockt alle Tabs eines OS-Fensters wieder ins Hauptfenster an und schließt es.
    pub fn redock(&mut self, window_id: u64) {
        let Some(idx) = self.os_windows.iter().position(|w| w.id == window_id) else {
            return;
        };
        let w = self.os_windows.remove(idx);
        for (_, tab) in w.dock.iter_all_tabs() {
            if self.dock.find_tab(tab).is_none() {
                if self.dock.main_surface().is_empty() {
                    self.dock = with_german_translations(DockState::new(vec![*tab]));
                    continue;
                }
                // Möglichst an die Ursprungsstelle zurück, sonst in den ersten Bereich.
                let surface = self.dock.main_surface_mut();
                match w.origin_node.map(NodeIndex).filter(|n| surface.leaf(*n).is_ok()) {
                    Some(node) => {
                        surface.set_focused_node(node);
                        surface.push_to_focused_leaf(*tab);
                    }
                    None if surface.focused_leaf().is_some() => surface.push_to_focused_leaf(*tab),
                    None => self.dock.push_to_first_leaf(*tab),
                }
            }
        }
    }

    /// Entfernt leere OS-Fenster und doppelte/fehlende Einträge (z. B. nach dem Laden).
    pub fn sanitize(&mut self) {
        self.os_windows.retain(|w| w.dock.iter_all_tabs().next().is_some());
        // Doppelte Tabs entfernen (nur das erste Vorkommen bleibt).
        let mut seen = Vec::new();
        let mut dups = Vec::new();
        for (path, tab) in self.dock.iter_all_tabs() {
            if seen.contains(tab) {
                dups.push(path);
            } else {
                seen.push(*tab);
            }
        }
        for p in dups.into_iter().rev() {
            self.dock.remove_tab(p);
        }
        for w in &mut self.os_windows {
            let dups: Vec<_> = w.dock.iter_all_tabs().filter(|(_, t)| seen.contains(t)).map(|(p, _)| p).collect();
            for p in dups.into_iter().rev() {
                w.dock.remove_tab(p);
            }
            seen.extend(w.dock.iter_all_tabs().map(|(_, t)| *t));
        }
        self.os_windows.retain(|w| w.dock.iter_all_tabs().next().is_some());
        self.dock = with_german_translations(std::mem::replace(&mut self.dock, DockState::new(vec![])));
        for w in &mut self.os_windows {
            w.dock = with_german_translations(std::mem::replace(&mut w.dock, DockState::new(vec![])));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut v: Vec<Tab>) -> Vec<Tab> {
        v.sort_by_key(|t| *t as u8);
        v
    }

    #[test]
    fn presets_contain_every_tab_once() {
        for p in Preset::ALL {
            let l = p.layout();
            assert_eq!(sorted(l.open_tabs()), sorted(Tab::ALL.to_vec()), "Preset {}", p.name());
        }
    }

    #[test]
    fn layout_roundtrips_through_ron() {
        let mut l = Preset::Map.layout();
        l.pop_out(Tab::Console, [400.0, 300.0]);
        let s = ron::ser::to_string_pretty(&l, Default::default()).unwrap();
        let back: WorkspaceLayout = ron::from_str(&s).unwrap();
        assert_eq!(sorted(back.open_tabs()), sorted(l.open_tabs()));
        assert_eq!(back.os_windows.len(), 1);
        assert_eq!(back.locate(Tab::Console), Some(TabLocation::OsWindow(1)));
    }

    #[test]
    fn pop_out_and_redock() {
        let mut l = Preset::Map.layout();
        let id = l.pop_out(Tab::Viewport, [800.0, 600.0]).unwrap();
        assert_eq!(l.locate(Tab::Viewport), Some(TabLocation::OsWindow(id)));
        assert!(l.dock.find_tab(&Tab::Viewport).is_none());
        assert!(l.pop_out(Tab::Viewport, [1.0, 1.0]).is_none(), "nur Tabs des Hauptfensters");
        l.redock(id);
        assert_eq!(l.locate(Tab::Viewport), Some(TabLocation::Main));
    }

    #[test]
    fn redock_returns_to_origin_leaf_if_it_still_exists() {
        let mut l = Preset::Map.layout();
        // Attribute in den Scenegraph-Bereich legen, damit dieser nach dem Lösen weiterbesteht.
        l.close(Tab::Attributes);
        let sg = l.dock.find_tab(&Tab::Scenegraph).unwrap();
        l.dock.main_surface_mut().set_focused_node(sg.node);
        l.dock.main_surface_mut().push_to_focused_leaf(Tab::Attributes);
        let id = l.pop_out(Tab::Attributes, [1.0, 1.0]).unwrap();
        // Fokus woanders hin, damit der Test nicht zufällig über den Fokus besteht.
        let vp = l.dock.find_tab(&Tab::Viewport).unwrap();
        l.dock.main_surface_mut().set_focused_node(vp.node);
        l.redock(id);
        let sg = l.dock.find_tab(&Tab::Scenegraph).unwrap();
        assert_eq!(l.dock.find_tab(&Tab::Attributes).unwrap().node, sg.node);
        assert!(l.os_windows.is_empty());
    }

    #[test]
    fn field_toolkit_is_a_normal_dock_tab() {
        let mut l = Preset::Map.layout();
        assert!(!l.is_open(Tab::FieldToolkit), "nicht Teil der Presets");
        l.toggle(Tab::FieldToolkit);
        assert_eq!(l.locate(Tab::FieldToolkit), Some(TabLocation::Main), "öffnet angedockt wie jeder Tab");
        assert!(l.os_windows.is_empty());
        let id = l.pop_out(Tab::FieldToolkit, [400.0, 600.0]).unwrap();
        assert_eq!(l.locate(Tab::FieldToolkit), Some(TabLocation::OsWindow(id)), "lässt sich herausziehen");
        l.toggle(Tab::FieldToolkit);
        assert!(!l.is_open(Tab::FieldToolkit));
    }

    #[test]
    fn window_menu_categories() {
        let standard: Vec<Tab> = Tab::MENU.into_iter().filter(|t| t.category().is_none()).collect();
        assert_eq!(standard, [Tab::Viewport, Tab::Scenegraph, Tab::Attributes, Tab::Material, Tab::MaterialList, Tab::Console, Tab::PythonConsole]);
        assert!(Tab::ALL.iter().all(|t| t.category().is_none()), "Standardfenster ohne Kategorie");
        let mut l = Preset::Map.layout();
        let id = l.open_floating(Tab::GroundTextures, [800.0, 600.0], Some([100.0, 50.0])).unwrap();
        assert_eq!(l.locate(Tab::GroundTextures), Some(TabLocation::OsWindow(id)), "frei, nicht angedockt");
        assert_eq!(l.os_windows.last().unwrap().pos, Some([100.0, 50.0]));
        assert!(l.open_floating(Tab::GroundTextures, [800.0, 600.0], None).is_none(), "schon offen → nur nach vorne");
        assert!(Tab::GroundTextures.floating_size().is_some() && Tab::Material.floating_size().is_none());
        assert_eq!(WindowCategory::Map.tabs(), vec![Tab::FieldToolkit, Tab::TerrainBrushes, Tab::GroundTextures, Tab::FoliageLayers], "Ground Textures unter Fenster → Map");
        assert!(WindowCategory::Vehicle.tabs().is_empty());
        assert_eq!(WindowCategory::Building.tabs(), vec![Tab::PlaceableToolkit], "Placeable Toolkit unter Fenster → Gebäude");
        let mut l = Preset::Map.layout();
        l.toggle(Tab::TerrainBrushes);
        assert_eq!(l.locate(Tab::TerrainBrushes), Some(TabLocation::Main));
        assert!(l.pop_out(Tab::TerrainBrushes, [400.0, 600.0]).is_some(), "lässt sich herausziehen");
    }

    #[test]
    fn material_list_opens_next_to_the_log_and_stays_visible() {
        let mut l = Preset::Map.layout();
        l.toggle(Tab::MaterialList);
        let node = |l: &WorkspaceLayout, t: Tab| l.dock.find_tab(&t).unwrap().node_path();
        assert_eq!(node(&l, Tab::MaterialList), node(&l, Tab::Console));
        let active = |l: &WorkspaceLayout, t: Tab| l.dock.leaf(node(l, t)).unwrap().tabs()[l.dock.leaf(node(l, t)).unwrap().active.0];
        l.reveal_material(false);
        assert_eq!((active(&l, Tab::Material), active(&l, Tab::MaterialList)), (Tab::Material, Tab::MaterialList));
        // beide im selben Bereich: ein einfacher Klick lässt die Liste vorne, „öffnen“ wechselt
        l.close(Tab::Material);
        l.reveal_material(false);
        assert!(!l.is_open(Tab::Material));
        let list = node(&l, Tab::MaterialList);
        l.dock.set_focused_node_and_surface(list);
        l.reveal_material(true);
        l.open_or_focus(Tab::MaterialList);
        l.reveal_material(false);
        assert_eq!(active(&l, Tab::Material), Tab::MaterialList);
        l.reveal_material(true);
        assert_eq!(active(&l, Tab::Material), Tab::Material);
    }

    #[test]
    fn toggle_closes_and_reopens() {
        let mut l = Preset::Vehicle.layout();
        l.toggle(Tab::Attributes);
        assert!(!l.is_open(Tab::Attributes));
        l.toggle(Tab::Attributes);
        assert!(l.is_open(Tab::Attributes));
        assert_eq!(l.open_tabs().len(), Tab::ALL.len());
    }

    #[test]
    fn open_into_empty_dock() {
        let mut l = Preset::Map.layout();
        for t in Tab::ALL {
            l.close(t);
        }
        assert!(l.open_tabs().is_empty());
        l.open_or_focus(Tab::Console);
        assert_eq!(l.open_tabs(), vec![Tab::Console]);
    }

    #[test]
    fn sanitize_removes_duplicates() {
        let mut l = Preset::Map.layout();
        l.dock.push_to_first_leaf(Tab::Console);
        l.os_windows.push(OsWindowLayout {
            id: 9,
            dock: DockState::new(vec![Tab::Viewport]),
            pos: None,
            size: [1.0, 1.0],
            origin_node: None,
        });
        l.sanitize();
        assert_eq!(sorted(l.open_tabs()), sorted(Tab::ALL.to_vec()));
        assert!(l.os_windows.is_empty());
    }
}
