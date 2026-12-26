//! Fenster (Tabs), Dock-Layouts und Workspace-Presets.

use eframe::egui;
use egui_dock::{DockState, Node, NodeIndex, NodePath, Split};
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
    /// Straßen aus Splines (Fahrbahn, Kreuzungen, Abschnitte, AI-Verkehr).
    RoadToolkit,
    /// Terrain-Pinsel (Höhe, Textur, Foliage, Info, Mesh).
    TerrainBrushes,
    PythonConsole,
    /// Alle Materialien der I3D (Übersicht zum Material-Fenster).
    MaterialList,
    /// Gebäude-XML: Animated Objects, Areas, Füllstände.
    PlaceableToolkit,
    /// „Config-Preview“: Fahrzeugkonfigurationen am offenen Modell (Name aus gespeicherten Layouts).
    VehicleToolkit,
    /// Bodentexturen des Terrains (Layer, CombinedLayer, Weight-Maps).
    GroundTextures,
    /// Foliage-Layer (FoliageMultiLayer, FoliageTypes, Density Maps).
    FoliageLayers,
    /// Kaufobjekte, Karten-Props, Prefabs und eigener Asset-Ordner.
    AssetBrowser,
    /// `modDesc.xml` und Shop-Einträge des offenen Mods.
    ModData,
    /// Clips der `.i3d.anim` abspielen und bearbeiten.
    Animation,
    /// Shop-Bild und Mod-Icon zeichnen und speichern.
    Icons,
    /// Mesh des ausgewählten Shapes: 3D- und UV-Ansicht, Tabellen, Prüfungen.
    MeshViewer,
    /// Schwebende Objekte, Startpunkt, Verkehr und Rigid Bodies prüfen.
    MapCheck,
    /// Gebäude auf der Map: `placeables.xml`, `uniqueId`, Baugrenze.
    MapPlaceables,
    /// Uhrzeit, Jahreszeit und Wetter der Ansicht, Voreinstellungen der environment.xml.
    Environment,
    /// Bäume, Foliage und Texturen nach Prozentanteilen malen, frei oder mit Masken.
    Placement,
    /// Skripte ansehen, schreiben und ausführen.
    ScriptEditor,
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
            WindowCategory::Vehicle => t!("Vehicle"),
            WindowCategory::Building => t!("Building"),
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
        Tab::MENU.into_iter().filter(|t| t.categories().contains(&self)).collect()
    }
}

impl Tab {
    /// Tabs der Workspace-Presets.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: [Tab; 5] = [Tab::Viewport, Tab::Scenegraph, Tab::Attributes, Tab::Material, Tab::Console];
    /// Einträge im Menü „Fenster“ (Presets + Werkzeug-Fenster wie das Field Toolkit).
    pub const MENU: [Tab; 24] = [
        Tab::Viewport, Tab::Scenegraph, Tab::Attributes, Tab::Material, Tab::MaterialList, Tab::MeshViewer, Tab::AssetBrowser, Tab::Animation, Tab::ModData, Tab::Icons, Tab::Console, Tab::PythonConsole, Tab::ScriptEditor, Tab::FieldToolkit,
        Tab::RoadToolkit, Tab::TerrainBrushes, Tab::Placement, Tab::GroundTextures, Tab::FoliageLayers, Tab::Environment, Tab::MapCheck, Tab::PlaceableToolkit, Tab::MapPlaceables, Tab::VehicleToolkit,
    ];

    /// Kategorien im Menü „Fenster“ (leer = Standardfenster oben im Menü). Ein Fenster kann unter mehreren stehen.
    pub fn categories(self) -> &'static [WindowCategory] {
        match self {
            Tab::FieldToolkit | Tab::RoadToolkit | Tab::TerrainBrushes | Tab::Placement | Tab::GroundTextures | Tab::FoliageLayers | Tab::Environment | Tab::MapCheck => &[WindowCategory::Map],
            Tab::VehicleToolkit => &[WindowCategory::Vehicle],
            Tab::PlaceableToolkit => &[WindowCategory::Building],
            Tab::MapPlaceables => &[WindowCategory::Map, WindowCategory::Building],
            _ => &[],
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Viewport => t!("Viewport"),
            Tab::Scenegraph => t!("Scenegraph"),
            Tab::Console => t!("Log"),
            Tab::PythonConsole => t!("Python console"),
            Tab::Attributes => t!("Attributes"),
            Tab::Material => "Material",
            Tab::MaterialList => t!("Material list"),
            Tab::FieldToolkit => t!("Field Toolkit"),
            Tab::RoadToolkit => t!("Road Toolkit"),
            Tab::VehicleToolkit => t!("Config preview"),
            Tab::PlaceableToolkit => t!("Placeable Toolkit"),
            Tab::TerrainBrushes => t!("Terrain Brushes"),
            Tab::GroundTextures => t!("Ground Textures"),
            Tab::FoliageLayers => t!("Foliage Layers"),
            Tab::AssetBrowser => t!("Asset Browser"),
            Tab::ModData => t!("Mod data"),
            Tab::Animation => t!("Animation"),
            Tab::Icons => t!("Icons"),
            Tab::MeshViewer => t!("Mesh viewer"),
            Tab::MapCheck => t!("Map check"),
            Tab::MapPlaceables => t!("Map placeables"),
            Tab::Environment => t!("Environment"),
            Tab::Placement => t!("Procedural Placement"),
            Tab::ScriptEditor => t!("Script Editor"),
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
            Tab::RoadToolkit => icons::ROAD_HORIZON,
            Tab::VehicleToolkit => icons::TRACTOR,
            Tab::PlaceableToolkit => icons::BARN,
            Tab::TerrainBrushes => icons::PAINT_BRUSH,
            Tab::GroundTextures => icons::STACK,
            Tab::FoliageLayers => icons::FLOWER_TULIP,
            Tab::AssetBrowser => icons::PACKAGE,
            Tab::ModData => icons::IDENTIFICATION_CARD,
            Tab::Animation => icons::FILM_STRIP,
            Tab::Icons => icons::IMAGE_SQUARE,
            Tab::MeshViewer => icons::POLYGON,
            Tab::MapCheck => icons::CHECK_CIRCLE,
            Tab::MapPlaceables => icons::BUILDINGS,
            Tab::Environment => icons::CLOUD_SUN,
            Tab::Placement => icons::TREE_EVERGREEN,
            Tab::ScriptEditor => icons::CODE,
        }
    }

    /// Größe, mit der das Fenster beim Öffnen frei (als eigenes OS-Fenster, mittig) erscheint; `None` = andocken.
    pub fn floating_size(self) -> Option<[f32; 2]> {
        match self {
            Tab::GroundTextures | Tab::FoliageLayers => Some([1040.0, 680.0]),
            Tab::Placement => Some([1180.0, 800.0]),
            Tab::ScriptEditor => Some([1120.0, 760.0]),
            Tab::MeshViewer => Some([1240.0, 800.0]),
            Tab::VehicleToolkit => Some([470.0, 680.0]),
            Tab::Icons => Some([470.0, 960.0]),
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
    /// Wo geschlossene Fenster zuletzt lagen, damit sie beim Wiedereinblenden dort erscheinen.
    #[serde(default)]
    pub closed: Vec<(Tab, ClosedPlace)>,
}

/// Letzter Platz eines geschlossenen Fensters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClosedPlace {
    /// Im Hauptfenster angedockt.
    Docked,
    /// Eigenes OS-Fenster mit dieser Lage.
    Floating { pos: Option<[f32; 2]>, size: [f32; 2] },
}

/// Ziel eines über Fenstergrenzen gezogenen Tabs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DropTarget {
    /// In den Dock-Bereich eines Fensters, möglichst in den Bereich `leaf` (sonst den fokussierten) – als weiterer
    /// Tab (`split: None`, Mitte des Andock-Kreuzes) oder als neuer Bereich daneben.
    Dock { window: TabLocation, leaf: Option<NodePath>, split: Option<Split> },
    /// In ein neues OS-Fenster (`pos` = linke obere Ecke in Bildschirmkoordinaten).
    NewWindow { pos: [f32; 2], size: [f32; 2] },
}

/// Legt einen Tab in einen Dock-Bereich: in `leaf` (bzw. mit `split` daneben), sonst den fokussierten oder ersten Bereich.
fn insert_into(dock: &mut DockState<Tab>, tab: Tab, leaf: Option<NodePath>, split: Option<Split>) {
    if dock.main_surface().is_empty() {
        *dock = with_translations(DockState::new(vec![tab]));
        return;
    }
    match leaf.filter(|p| dock.leaf(*p).is_ok()) {
        Some(path) if split.is_some() => {
            let [_, new] = dock.split(path, split.unwrap(), 0.5, Node::leaf_with(vec![tab]));
            dock.set_focused_node_and_surface(NodePath::new(path.surface, new));
        }
        Some(path) => {
            dock.set_focused_node_and_surface(path);
            dock.push_to_focused_leaf(tab);
        }
        None if dock.focused_leaf().is_some() => dock.push_to_focused_leaf(tab),
        None => dock.push_to_first_leaf(tab),
    }
}

/// Mitgelieferte Presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Map,
    Vehicle,
}

impl Preset {
    pub const ALL: [Preset; 2] = [Preset::Map, Preset::Vehicle];

    /// Name in den Einstellungen, unabhängig von der Sprache.
    pub fn name(self) -> &'static str {
        match self {
            Preset::Map => "Map",
            Preset::Vehicle => "Vehicle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::Map => t!("Map"),
            Preset::Vehicle => t!("Vehicle"),
        }
    }

    /// Preset zu einem gespeicherten Namen; „Fahrzeug“ steht in Einstellungen vor der Sprachauswahl.
    pub fn by_name(name: &str) -> Option<Preset> {
        Self::ALL.into_iter().find(|p| p.name() == name || p.label() == name || (*p == Preset::Vehicle && name == "Fahrzeug"))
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
        WorkspaceLayout { dock: with_translations(dock), os_windows: Vec::new(), closed: Vec::new() }
    }
}

/// Texte der egui_dock-Kontextmenüs in der Sprache der Oberfläche.
pub fn with_translations(mut dock: DockState<Tab>) -> DockState<Tab> {
    let t = &mut dock.translations;
    t.tab_context_menu.close_button = t!("Close").into();
    t.tab_context_menu.eject_button = t!("Detach as floating window").into();
    t.leaf.close_button_disabled_tooltip = t!("Contains windows that cannot be closed").into();
    t.leaf.close_all_button = t!("Close all").into();
    t.leaf.minimize_button = t!("Minimize").into();
    dock
}

/// Wo ein Tab gerade liegt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabLocation {
    Main,
    OsWindow(u64),
}

impl WorkspaceLayout {
    /// Nach einem Sprachwechsel: Die Kontextmenüs der Docks merken sich ihre Texte.
    pub fn translate(&mut self) {
        for dock in std::iter::once(&mut self.dock).chain(self.os_windows.iter_mut().map(|w| &mut w.dock)) {
            *dock = with_translations(std::mem::replace(dock, DockState::new(vec![])));
        }
    }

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
        insert_into(&mut self.dock, tab, None, None);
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

    /// Öffnet ein breites Fenster (Materialliste, Asset Browser) beim Log unten, sonst wie jedes Fenster.
    pub fn open_beside_log(&mut self, tab: Tab) {
        self.open_beside(tab, Tab::Console);
    }

    fn open_beside(&mut self, tab: Tab, neighbour: Tab) {
        if !self.is_open(tab) {
            if let Some(path) = self.dock.find_tab(&neighbour) {
                self.dock.set_focused_node_and_surface(path.node_path());
                // Der Log-Bereich ist für Kacheln zu flach. Eine vom Nutzer gewählte Höhe bleibt beim Wiederöffnen.
                if tab == Tab::AssetBrowser && self.closed_place(tab).is_none() {
                    if let Some(parent) = path.node.parent().filter(|p| path.node == p.right()) {
                        if let Node::Vertical(split) = &mut self.dock[path.surface][parent] {
                            split.fraction = split.fraction.min(0.6);
                        }
                    }
                }
            }
        }
        self.open_or_focus(tab);
    }

    /// Schließt einen Tab, egal wo er liegt, und merkt sich seinen Platz fürs Wiedereinblenden.
    pub fn close(&mut self, tab: Tab) {
        if let Some(path) = self.dock.find_tab(&tab) {
            self.dock.remove_tab(path);
            self.remember_closed(tab, ClosedPlace::Docked);
        }
        let mut place = None;
        for w in &mut self.os_windows {
            if let Some(path) = w.dock.find_tab(&tab) {
                w.dock.remove_tab(path);
                place = Some(ClosedPlace::Floating { pos: w.pos, size: w.size });
            }
        }
        if let Some(p) = place {
            self.remember_closed(tab, p);
        }
        self.os_windows.retain(|w| w.dock.iter_all_tabs().next().is_some());
    }

    /// Schließt ein OS-Fenster samt seiner Tabs (X des Windows-Fensters). Nichts wird ins Hauptfenster verschoben.
    pub fn close_window(&mut self, window_id: u64) {
        let Some(idx) = self.os_windows.iter().position(|w| w.id == window_id) else {
            return;
        };
        let w = self.os_windows.remove(idx);
        for (_, tab) in w.dock.iter_all_tabs() {
            self.remember_closed(*tab, ClosedPlace::Floating { pos: w.pos, size: w.size });
        }
    }

    pub fn remember_closed(&mut self, tab: Tab, place: ClosedPlace) {
        self.closed.retain(|(t, _)| *t != tab);
        self.closed.push((tab, place));
    }

    /// Letzter Platz eines geschlossenen Tabs (`None` = noch nie geschlossen).
    pub fn closed_place(&self, tab: Tab) -> Option<ClosedPlace> {
        self.closed.iter().find(|(t, _)| *t == tab).map(|(_, p)| *p)
    }

    pub fn dock_of(&self, window: TabLocation) -> Option<&DockState<Tab>> {
        match window {
            TabLocation::Main => Some(&self.dock),
            TabLocation::OsWindow(id) => self.os_windows.iter().find(|w| w.id == id).map(|w| &w.dock),
        }
    }

    fn dock_of_mut(&mut self, window: TabLocation) -> Option<&mut DockState<Tab>> {
        match window {
            TabLocation::Main => Some(&mut self.dock),
            TabLocation::OsWindow(id) => self.os_windows.iter_mut().find(|w| w.id == id).map(|w| &mut w.dock),
        }
    }

    /// Verschiebt einen offenen Tab in ein anderes Fenster (Ziehen über Fenstergrenzen). Leere OS-Fenster
    /// verschwinden. Gibt bei [`DropTarget::NewWindow`] die neue Fenster-ID zurück.
    pub fn move_tab(&mut self, tab: Tab, target: DropTarget) -> Option<u64> {
        let src = self.locate(tab)?;
        if let DropTarget::Dock { window, .. } = target {
            if window == src || self.dock_of(window).is_none() {
                return None;
            }
        }
        let dock = self.dock_of_mut(src)?;
        let path = dock.find_tab(&tab)?;
        dock.remove_tab(path);
        let new_id = match target {
            DropTarget::Dock { window, leaf, split } => {
                insert_into(self.dock_of_mut(window)?, tab, leaf, split);
                None
            }
            DropTarget::NewWindow { pos, size } => Some(self.push_window(vec![tab], Some(pos), size, None)),
        };
        self.os_windows.retain(|w| w.dock.iter_all_tabs().next().is_some());
        new_id
    }

    fn push_window(&mut self, tabs: Vec<Tab>, pos: Option<[f32; 2]>, size: [f32; 2], origin_node: Option<usize>) -> u64 {
        let id = self.os_windows.iter().map(|w| w.id).max().map_or(1, |m| m + 1);
        self.os_windows.push(OsWindowLayout { id, dock: with_translations(DockState::new(tabs)), pos, size, origin_node });
        id
    }

    /// Macht aus schwebenden egui_dock-Fenstern (Tab „ins Nichts“ eines Bereichs fallen gelassen) eigene OS-Fenster
    /// an `pos` (Bildschirm). Gibt die neuen Fenster-IDs zurück.
    pub fn detach_window_surfaces(&mut self, window: TabLocation, pos: Option<[f32; 2]>) -> Vec<u64> {
        let Some(dock) = self.dock_of_mut(window) else {
            return Vec::new();
        };
        let surfaces: Vec<_> = dock.iter_surfaces_indexed().map(|(i, _)| i).filter(|i| !i.is_main()).collect();
        let mut groups = Vec::new();
        for i in surfaces.into_iter().rev() {
            if let Some(surface) = dock.remove_surface(i) {
                let tabs: Vec<Tab> = surface.iter_nodes().flat_map(|n| n.iter_tabs().copied().collect::<Vec<_>>()).collect();
                if !tabs.is_empty() {
                    groups.push(tabs);
                }
            }
        }
        groups
            .into_iter()
            .rev()
            .map(|tabs| {
                let size = tabs[0].floating_size().unwrap_or(if tabs[0] == Tab::Viewport { [960.0, 640.0] } else { [480.0, 520.0] });
                self.push_window(tabs, pos, size, None)
            })
            .collect()
    }

    pub fn toggle(&mut self, tab: Tab) {
        if self.is_open(tab) {
            self.close(tab);
        } else if matches!(tab, Tab::MaterialList | Tab::AssetBrowser) {
            self.open_beside_log(tab);
        } else if tab == Tab::Environment {
            // Hohes, schmales Formular: rechts neben die Attribute statt in die zuletzt benutzte Leiste
            self.open_beside(tab, Tab::Attributes);
        } else if tab == Tab::ScriptEditor {
            // Angedockt braucht der Code die große Fläche des Viewports.
            self.open_beside(tab, Tab::Viewport);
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
        Some(self.push_window(vec![tab], pos, size, None))
    }

    /// Löst einen Tab aus dem Hauptfenster in ein neues OS-Fenster.
    pub fn pop_out(&mut self, tab: Tab, size: [f32; 2]) -> Option<u64> {
        let path = self.dock.find_tab(&tab)?;
        // Knotenindizes sind nur stabil, solange der Bereich weiterbesteht (egui_dock entfernt leere
        // Bereiche und ordnet den Baum um) – daher nur merken, wenn weitere Tabs darin bleiben.
        let leaf_survives = self.dock.leaf(path.node_path()).is_ok_and(|l| l.tabs().len() > 1);
        let origin_node = (path.surface == egui_dock::SurfaceIndex::main() && leaf_survives).then_some(path.node.0);
        self.dock.remove_tab(path)?;
        Some(self.push_window(vec![tab], None, size, origin_node))
    }

    /// Dockt alle Tabs eines OS-Fensters wieder ins Hauptfenster an und schließt es.
    pub fn redock(&mut self, window_id: u64) {
        let Some(idx) = self.os_windows.iter().position(|w| w.id == window_id) else {
            return;
        };
        let w = self.os_windows.remove(idx);
        // Möglichst an die Ursprungsstelle zurück, sonst in den fokussierten bzw. ersten Bereich.
        let origin = w.origin_node.map(|n| NodePath::new(egui_dock::SurfaceIndex::main(), NodeIndex(n)));
        for (_, tab) in w.dock.iter_all_tabs() {
            if self.dock.find_tab(tab).is_none() {
                insert_into(&mut self.dock, *tab, origin, None);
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
        self.dock = with_translations(std::mem::replace(&mut self.dock, DockState::new(vec![])));
        for w in &mut self.os_windows {
            w.dock = with_translations(std::mem::replace(&mut w.dock, DockState::new(vec![])));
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
    fn tabs_move_between_main_and_os_windows_by_dragging() {
        let mut l = Preset::Map.layout();
        // Hauptfenster → nirgendwohin gezogen: neues OS-Fenster an der Mausposition
        let id = l.move_tab(Tab::Attributes, DropTarget::NewWindow { pos: [300.0, 200.0], size: [400.0, 500.0] }).unwrap();
        assert_eq!(l.locate(Tab::Attributes), Some(TabLocation::OsWindow(id)));
        assert_eq!(l.os_windows[0].pos, Some([300.0, 200.0]));
        // Hauptfenster → in das OS-Fenster
        assert_eq!(l.move_tab(Tab::Console, DropTarget::Dock { window: TabLocation::OsWindow(id), leaf: None, split: None }), None);
        assert_eq!(l.locate(Tab::Console), Some(TabLocation::OsWindow(id)));
        // OS-Fenster → in einen bestimmten Bereich des Hauptfensters
        let sg = l.dock.find_tab(&Tab::Scenegraph).unwrap().node_path();
        l.move_tab(Tab::Attributes, DropTarget::Dock { window: TabLocation::Main, leaf: Some(sg), split: None });
        assert_eq!(l.dock.find_tab(&Tab::Attributes).unwrap().node_path(), l.dock.find_tab(&Tab::Scenegraph).unwrap().node_path());
        let leaf = l.dock.leaf(l.dock.find_tab(&Tab::Attributes).unwrap().node_path()).unwrap();
        assert_eq!(leaf.tabs()[leaf.active.0], Tab::Attributes, "abgelegter Tab ist vorne");
        // letzter Tab raus → leeres OS-Fenster verschwindet
        l.move_tab(Tab::Console, DropTarget::Dock { window: TabLocation::Main, leaf: None, split: None });
        assert!(l.os_windows.is_empty());
        assert_eq!(sorted(l.open_tabs()), sorted(Tab::ALL.to_vec()), "nichts geht verloren");
        // ins eigene Fenster bzw. in ein unbekanntes: nichts passiert
        assert_eq!(l.move_tab(Tab::Console, DropTarget::Dock { window: TabLocation::Main, leaf: None, split: None }), None);
        assert_eq!(l.move_tab(Tab::Console, DropTarget::Dock { window: TabLocation::OsWindow(99), leaf: None, split: None }), None);
        assert_eq!(l.locate(Tab::Console), Some(TabLocation::Main));
    }

    #[test]
    fn tab_dropped_beside_the_dock_cross_becomes_an_os_window() {
        let mut l = Preset::Map.layout();
        // egui_dock legt einen neben das Kreuz fallen gelassenen Tab als schwebendes Fenster ab
        let path = l.dock.find_tab(&Tab::Console).unwrap();
        l.dock.detach_tab(path, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0)));
        let ids = l.detach_window_surfaces(TabLocation::Main, Some([700.0, 300.0]));
        assert_eq!(ids.len(), 1);
        assert_eq!(l.locate(Tab::Console), Some(TabLocation::OsWindow(ids[0])));
        assert_eq!(l.os_windows[0].pos, Some([700.0, 300.0]));
        assert_eq!(l.dock.iter_surfaces().count(), 1, "kein schwebendes Fenster mehr im Hauptfenster");
        assert_eq!(sorted(l.open_tabs()), sorted(Tab::ALL.to_vec()));
    }

    #[test]
    fn dropping_on_a_side_of_the_dock_cross_splits_the_area() {
        let mut l = Preset::Map.layout();
        let id = l.open_floating(Tab::GroundTextures, [800.0, 600.0], None).unwrap();
        let vp = l.dock.find_tab(&Tab::Viewport).unwrap().node_path();
        l.move_tab(Tab::GroundTextures, DropTarget::Dock { window: TabLocation::Main, leaf: Some(vp), split: Some(Split::Left) });
        let gt = l.dock.find_tab(&Tab::GroundTextures).unwrap().node_path();
        let vp = l.dock.find_tab(&Tab::Viewport).unwrap().node_path();
        assert_ne!(gt, vp, "eigener Bereich neben dem Viewport");
        assert!(l.locate(Tab::GroundTextures) == Some(TabLocation::Main) && l.os_windows.iter().all(|w| w.id != id));
    }

    #[test]
    fn closing_an_os_window_closes_its_tabs_and_remembers_the_place() {
        let mut l = Preset::Map.layout();
        let id = l.open_floating(Tab::GroundTextures, [800.0, 600.0], Some([10.0, 20.0])).unwrap();
        l.move_tab(Tab::Console, DropTarget::Dock { window: TabLocation::OsWindow(id), leaf: None, split: None });
        l.close_window(id);
        assert!(l.os_windows.is_empty());
        assert!(!l.is_open(Tab::GroundTextures) && !l.is_open(Tab::Console), "nicht ins Hauptfenster geschoben");
        let float = ClosedPlace::Floating { pos: Some([10.0, 20.0]), size: [800.0, 600.0] };
        assert_eq!(l.closed_place(Tab::GroundTextures), Some(float));
        assert_eq!(l.closed_place(Tab::Console), Some(float));
        // angedockt geschlossen → merkt sich „angedockt“
        l.open_or_focus(Tab::GroundTextures);
        l.close(Tab::GroundTextures);
        assert_eq!(l.closed_place(Tab::GroundTextures), Some(ClosedPlace::Docked));
        let s = ron::ser::to_string(&l).unwrap();
        let back: WorkspaceLayout = ron::from_str(&s).unwrap();
        assert_eq!(back.closed_place(Tab::Console), Some(float));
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
    fn asset_browser_opens_beside_the_log_with_room_for_tiles() {
        let mut l = Preset::Map.layout();
        let fraction = |l: &WorkspaceLayout| match &l.dock.main_surface()[NodeIndex::root()] {
            Node::Vertical(split) => split.fraction,
            _ => panic!("Log liegt unten"),
        };
        l.toggle(Tab::AssetBrowser);
        let node = |l: &WorkspaceLayout, tab| l.dock.find_tab(&tab).unwrap().node_path();
        assert_eq!(node(&l, Tab::AssetBrowser), node(&l, Tab::Console));
        assert_eq!(fraction(&l), 0.6);
        // Danach gilt die Höhe des Nutzers
        if let Node::Vertical(split) = &mut l.dock.main_surface_mut()[NodeIndex::root()] {
            split.fraction = 0.8;
        }
        l.toggle(Tab::AssetBrowser);
        l.toggle(Tab::AssetBrowser);
        assert_eq!(fraction(&l), 0.8);
    }

    #[test]
    fn window_menu_categories() {
        let standard: Vec<Tab> = Tab::MENU.into_iter().filter(|t| t.categories().is_empty()).collect();
        assert_eq!(standard, [Tab::Viewport, Tab::Scenegraph, Tab::Attributes, Tab::Material, Tab::MaterialList, Tab::MeshViewer, Tab::AssetBrowser, Tab::Animation, Tab::ModData, Tab::Icons, Tab::Console, Tab::PythonConsole, Tab::ScriptEditor]);
        assert!(Tab::ALL.iter().all(|t| t.categories().is_empty()), "Standardfenster ohne Kategorie");
        let mut l = Preset::Map.layout();
        let id = l.open_floating(Tab::GroundTextures, [800.0, 600.0], Some([100.0, 50.0])).unwrap();
        assert_eq!(l.locate(Tab::GroundTextures), Some(TabLocation::OsWindow(id)), "frei, nicht angedockt");
        assert_eq!(l.os_windows.last().unwrap().pos, Some([100.0, 50.0]));
        assert!(l.open_floating(Tab::GroundTextures, [800.0, 600.0], None).is_none(), "schon offen → nur nach vorne");
        assert!(Tab::GroundTextures.floating_size().is_some() && Tab::Material.floating_size().is_none());
        assert_eq!(WindowCategory::Map.tabs(), vec![Tab::FieldToolkit, Tab::RoadToolkit, Tab::TerrainBrushes, Tab::Placement, Tab::GroundTextures, Tab::FoliageLayers, Tab::Environment, Tab::MapCheck, Tab::MapPlaceables], "Ground Textures unter Fenster → Map");
        assert_eq!(WindowCategory::Vehicle.tabs(), vec![Tab::VehicleToolkit]);
        assert_eq!(WindowCategory::Building.tabs(), vec![Tab::PlaceableToolkit, Tab::MapPlaceables], "Placeable Toolkit unter Fenster → Gebäude, Placeables der Map unter beiden");
        assert_eq!(Tab::VehicleToolkit.title(), "Config preview");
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
