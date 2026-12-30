//! Fenster „Asset Browser“: Kaufobjekte und Karten-Props des Basegames, Inhalte des Mods und ein eigener Asset-Ordner.
//!
//! Kacheln lassen sich in den Viewport ziehen, auch aus einem eigenen OS-Fenster: Windows liefert die Maus beim Ziehen
//! weiter an das Ursprungsfenster, der Viewport vergleicht deshalb Bildschirmkoordinaten ([`AssetDrag`]).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use render::glam::{Vec2, Vec3};
use scene::asset_catalog::{self, Asset};
use serde::{Deserialize, Serialize};

use super::widgets::{self, Message, Thumb, Thumbs, FOOTER_BUTTON};
use super::OpenMap;
use crate::dialog::bar;
use crate::gizmo::View;
use crate::theme::Theme;

const TILE: egui::Vec2 = vec2(108.0, 134.0);
const IMAGE: f32 = 86.0;
const LIST_WIDTH: f32 = 210.0;
/// So weit vor der Kamera landet ein Asset, wenn unter der Viewport-Mitte keine Oberfläche liegt.
const FALLBACK_DISTANCE: f32 = 15.0;

/// Gespeicherte Einstellungen des Fensters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetSettings {
    /// Eigener Asset-Ordner.
    pub folder: PathBuf,
    /// Als ReferenceNode einfügen (sonst als eigene Objekte in der Map).
    pub reference: bool,
}

impl Default for AssetSettings {
    fn default() -> Self {
        let user = crate::config::config_dir().unwrap_or_else(|| crate::config::local_dir(""));
        Self { folder: user.join(crate::config::ASSETS), reference: true }
    }
}

impl AssetSettings {
    /// Nie benutzter Standardordner von vor Version 1.0 (`Dokumente/Better GE/Assets`): neuen Standard nehmen.
    pub fn replace_unused_legacy_folder(&mut self) {
        let legacy = dirs::document_dir().map(|d| d.join("Better GE").join("Assets"));
        if legacy.is_some_and(|l| l == self.folder && !l.exists()) {
            self.folder = Self::default().folder;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Source {
    #[default]
    Basegame,
    Mod,
    Folder,
}

impl Source {
    const ALL: [Source; 3] = [Source::Basegame, Source::Mod, Source::Folder];

    fn label(self) -> &'static str {
        match self {
            Source::Basegame => t!("Base game"),
            Source::Mod => t!("Mod"),
            Source::Folder => t!("Folder"),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Source::Basegame => t!("Everything you can buy in the game, plus the props and buildings of the base game maps"),
            Source::Mod => t!("Prefabs, placeables and all other i3ds in the folder of the open I3D"),
            Source::Folder => t!("Your own asset folder for all I3Ds. Subfolders become categories."),
        }
    }
}

/// Im Hintergrund eingelesene Liste einer Quelle.
#[derive(Default)]
struct Listing {
    /// Wofür die Liste gilt (Ordner, geöffnete Map).
    key: Option<(PathBuf, Option<PathBuf>)>,
    assets: Arc<Vec<Asset>>,
    rx: Option<Receiver<Arc<Vec<Asset>>>>,
}

impl Listing {
    /// Einlesen, wenn sich die Quelle geändert hat oder `refresh` es verlangt. Die alte Liste bleibt so lange sichtbar.
    fn request(&mut self, ctx: &egui::Context, key: (PathBuf, Option<PathBuf>), refresh: bool, load: impl FnOnce() -> Arc<Vec<Asset>> + Send + 'static) {
        let new = self.key.as_ref() != Some(&key);
        if new {
            self.assets = Default::default();
        }
        if !new && !refresh {
            return;
        }
        self.key = Some(key);
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("asset-list".into()).spawn(move || {
            let _ = tx.send(load());
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(list) => {
                self.assets = list;
                self.rx = None;
            }
            Err(TryRecvError::Disconnected) => self.rx = None,
            Err(TryRecvError::Empty) => {}
        }
    }
}

/// Gewählte Kategorie und Gruppe (leer = alles).
type Place = (String, String);

/// Zu welchen Eingaben [`AssetBrowserState::shown`] gehört: Suche, Kategorie.
type ShownKey = (String, Place);

#[derive(Default)]
struct Shown {
    key: Option<ShownKey>,
    /// Liste, auf die sich `tiles` bezieht. Die Quelle kann mitten im Bild wechseln.
    assets: Arc<Vec<Asset>>,
    tiles: Vec<usize>,
    /// Kategorien mit Treffern: Anzahl, Gruppen mit Anzahl.
    tree: BTreeMap<String, (usize, BTreeMap<String, usize>)>,
    total: usize,
}

#[derive(Default)]
pub struct AssetBrowserState {
    pub settings: AssetSettings,
    /// Einstellungen geändert → Config speichern.
    pub settings_changed: bool,
    source: Source,
    lists: [Listing; 3],
    places: [Place; 3],
    /// Aufgeklappte Kategorien.
    expanded: HashSet<String>,
    search: String,
    /// [`Asset::id`] der gewählten Kachel.
    selected: Option<String>,
    shown: Shown,
    thumbs: Thumbs,
    refresh: bool,
    had_focus: bool,
    status: Message,
    #[cfg(test)]
    first_tile: Option<egui::Rect>,
}

impl AssetBrowserState {
    pub fn with_settings(settings: AssetSettings) -> Self {
        Self { settings, ..Default::default() }
    }

    /// Kategorien und Namen gibt es je Sprache: Listen neu einlesen.
    pub fn language_changed(&mut self) {
        self.lists = Default::default();
        self.places = Default::default();
        self.expanded.clear();
    }

    #[cfg(test)]
    pub fn show_folder(&mut self) {
        self.source = Source::Folder;
    }

    /// Fläche der ersten Kachel im letzten Bild.
    #[cfg(test)]
    pub fn first_tile(&self) -> Option<egui::Rect> {
        self.first_tile
    }
}

// ------------------------------------------------------------------ Ziehen

/// Ein Asset, das gerade aus dem Browser gezogen wird.
pub struct AssetDrag {
    asset: Asset,
    reference: bool,
    /// Maus in Bildschirmkoordinaten.
    pos: egui::Pos2,
    /// Fenster des Browsers. Über ihm selbst zählt ein verdeckter Viewport nicht als Ziel.
    window: egui::ViewportId,
    over_window: bool,
    released: bool,
    image: Option<egui::TextureId>,
    bounds: widgets::Background<Option<(Vec3, Vec3)>>,
    /// Punkt unter der Maus, vom Viewport bestimmt.
    target: Option<Vec3>,
}

/// Verbindung zwischen Browser und Viewport.
#[derive(Default)]
pub struct AssetDrop {
    pub drag: Option<AssetDrag>,
    /// Ergebnis des Ablegens für die Statuszeile des Browsers.
    result: Option<Result<String, String>>,
    /// Losgelassen, aber noch von keinem Viewport abgeholt.
    stale: bool,
}

impl AssetDrop {
    /// Wie aus einem eigenen OS-Fenster gezogen und bei `pos` (Bildschirm) losgelassen.
    #[cfg(test)]
    pub fn release_from_other_window(&mut self, file: &Path, pos: egui::Pos2, over_window: bool) {
        let asset = asset_catalog::folder(file.parent().unwrap(), &Default::default(), None).into_iter().find(|a| a.file == file).unwrap();
        let window = egui::ViewportId::from_hash_of("asset-window");
        self.drag = Some(AssetDrag { asset, reference: true, pos, window, over_window, released: true, image: None, bounds: Default::default(), target: None });
    }

    /// Am Ende jedes Bildes: Ein losgelassenes Asset, das kein Viewport angenommen hat, verwerfen.
    pub fn end_frame(&mut self) {
        let released = self.drag.as_ref().is_some_and(|d| d.released);
        if released && self.stale {
            self.drag = None;
        }
        self.stale = released && self.drag.is_some();
    }
}

/// Linke obere Ecke dieses Fensters auf dem Bildschirm.
fn window_origin(ctx: &egui::Context) -> egui::Vec2 {
    ctx.input(|i| i.viewport().inner_rect).map_or(egui::Vec2::ZERO, |r| r.min.to_vec2())
}

impl AssetDrag {
    fn local(&self, ctx: &egui::Context) -> egui::Pos2 {
        self.pos - window_origin(ctx)
    }

    /// Bild und Name neben der Maus.
    fn paint_ghost(&self, ctx: &egui::Context, theme: &Theme) {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("asset-drag")));
        let rect = egui::Rect::from_min_size(self.local(ctx) + vec2(14.0, 14.0), vec2(64.0, 64.0));
        painter.rect(rect, theme.compact_radius(), theme.bg_panel.c().gamma_multiply(0.85), egui::Stroke::new(1.0, theme.accent.c()), egui::StrokeKind::Outside);
        match self.image {
            Some(id) => {
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                painter.image(id, rect.shrink(3.0), uv, egui::Color32::WHITE);
            }
            None => {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, icons::CUBE, egui::FontId::proportional(28.0), theme.text_weak.c());
            }
        }
    }
}

/// Eingabe des Viewports: Ziel unter der Maus bestimmen und beim Loslassen einfügen.
#[allow(clippy::too_many_arguments)]
pub fn viewport_drop(ui: &egui::Ui, slot: &mut AssetDrop, o: &mut OpenMap, view: &View, rect: egui::Rect, max_dist: f32, use_view_distance: bool, enabled: bool) {
    let ctx = ui.ctx();
    let Some(drag) = &mut slot.drag else { return };
    drag.target = None;
    let local = drag.local(ctx);
    let here = drag.window == ctx.viewport_id();
    if !enabled || !rect.contains(local) || (drag.over_window && !here) {
        return;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    drag.bounds.poll(ctx);
    let ray = view.ray(Vec2::new(local.x, local.y));
    drag.target = crate::placement::surface_point(o, &ray, ray.origin, use_view_distance, max_dist, &HashSet::new());
    if !drag.released {
        return;
    }
    let Some(drag) = slot.drag.take() else { return };
    slot.result = Some(match drag.target {
        Some(point) => insert(o, &drag.asset, drag.reference, point),
        None => Err(t!("There is no surface under the mouse").into()),
    });
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

/// Zeichnet Ziel und Ausmaße des gezogenen Assets in den Viewport.
pub fn paint_drop(ui: &egui::Ui, slot: &AssetDrop, view: &View, theme: &Theme) {
    let Some(drag) = &slot.drag else { return };
    let ctx = ui.ctx();
    let Some(point) = drag.target else { return };
    let painter = ui.painter();
    let line = |a: Vec3, b: Vec3, width: f32| {
        if let (Some(a), Some(b)) = (view.project(a), view.project(b)) {
            let points = [egui::pos2(a.x, a.y), egui::pos2(b.x, b.y)];
            painter.line_segment(points, egui::Stroke::new(width + 2.0, egui::Color32::from_black_alpha(110)));
            painter.line_segment(points, egui::Stroke::new(width, theme.accent.c()));
        }
    };
    if let Some((lo, hi)) = drag.bounds.get().and_then(|b| *b) {
        for [a, b] in scene::math::box_edges(&scene::math::box_corners(lo + point, hi + point)) {
            line(a, b, 1.5);
        }
    }
    let r = view.world_per_px(point) * 14.0;
    for axis in [Vec3::X, Vec3::Z] {
        line(point - axis * r, point + axis * r, 2.0);
    }
    if drag.window != ctx.viewport_id() {
        drag.paint_ghost(ctx, theme);
    }
}

fn insert(o: &mut OpenMap, asset: &Asset, reference: bool, point: Vec3) -> Result<String, String> {
    if o.map.in_transaction() {
        return Err(t!("Finish the current edit first").into());
    }
    match o.map.insert_asset(&asset.file, asset.node.as_deref(), reference, point) {
        Ok(_) => Ok(t!("{} inserted", asset.name)),
        Err(e) => Err(t!("{} not inserted: {e}", asset.name)),
    }
}

/// Punkt in der Mitte des Viewports (Doppelklick, „Einfügen“).
pub(crate) fn view_center(o: &OpenMap) -> Vec3 {
    let Some(ray) = o.last_view_ray else { return Vec3::ZERO };
    crate::placement::surface_point(o, &ray, ray.origin, false, 2000.0, &HashSet::new()).unwrap_or_else(|| ray.origin + ray.dir * FALLBACK_DISTANCE)
}

// ------------------------------------------------------------------ Fenster

pub fn ui(ui: &mut egui::Ui, st: &mut AssetBrowserState, slot: &mut AssetDrop, mut open: Option<&mut OpenMap>, theme: &Theme) {
    match slot.result.take() {
        Some(Ok(text)) => st.status.ok(text),
        Some(Err(text)) => st.status.fail(text),
        None => {}
    }
    load(ui.ctx(), st, open.as_deref());
    update_shown(st);

    egui::Panel::bottom(egui::Id::new("asset-footer")).frame(bar(theme)).show(ui, |ui| footer(ui, st, open.as_deref_mut(), theme));
    egui::Panel::left(egui::Id::new("asset-categories"))
        .resizable(true)
        .default_size(LIST_WIDTH)
        .size_range(170.0..=360.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 8, top: 6, bottom: 6 }))
        .show(ui, |ui| sources(ui, st, theme));
    egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 6, top: 6, bottom: 6 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        header(ui, st, open.as_deref());
        ui.add_space(4.0);
        tiles(ui, st, slot, open, theme);
    });
    track_drag(ui.ctx(), slot, theme);
}

fn load(ctx: &egui::Context, st: &mut AssetBrowserState, open: Option<&OpenMap>) {
    // Dateien kommen meist über den Explorer dazu: beim Zurückkehren neu einlesen.
    let focus = ctx.input(|i| i.viewport().focused).unwrap_or(true);
    let returned = focus && !std::mem::replace(&mut st.had_focus, focus) && st.source != Source::Basegame;
    let refresh = std::mem::take(&mut st.refresh);
    if refresh {
        st.thumbs = Thumbs::default();
    }
    let paths = open.map(|o| o.map.path_config().clone()).unwrap_or_default();
    let list = &mut st.lists[st.source as usize];
    match st.source {
        // Das Basegame ändert sich nicht, während der Editor läuft.
        Source::Basegame => list.request(ctx, (paths.data_dir.clone(), None), false, move || asset_catalog::basegame(&paths)),
        Source::Mod => {
            let map = open.and_then(|o| o.map.path()).map(Path::to_path_buf);
            match map.as_deref().and_then(asset_catalog::project_dir) {
                Some(dir) => list.request(ctx, (dir.clone(), map.clone()), refresh || returned, move || Arc::new(asset_catalog::folder(&dir, &paths, map.as_deref()))),
                None => *list = Listing::default(),
            }
        }
        Source::Folder => {
            let dir = st.settings.folder.clone();
            list.request(ctx, (dir.clone(), None), refresh || returned, move || Arc::new(asset_catalog::folder(&dir, &paths, None)));
        }
    }
    list.poll();
}

/// Treffer und Kategorienbaum nur bei Änderungen neu bestimmen.
fn update_shown(st: &mut AssetBrowserState) {
    let assets = st.lists[st.source as usize].assets.clone();
    let place = &st.places[st.source as usize];
    let key = (st.search.clone(), place.clone());
    if st.shown.key.as_ref() == Some(&key) && Arc::ptr_eq(&st.shown.assets, &assets) {
        return;
    }
    let hits: Vec<usize> = (0..assets.len()).filter(|&i| assets[i].matches(&st.search)).collect();
    let tree = asset_catalog::categories(hits.iter().map(|&i| &assets[i]));
    let own = |groups: BTreeMap<&str, usize>| groups.into_iter().map(|(g, n)| (g.to_string(), n)).collect();
    st.shown.tree = tree.into_iter().map(|(c, (n, groups))| (c.to_string(), (n, own(groups)))).collect();
    st.shown.total = hits.len();
    let (category, group) = place;
    st.shown.tiles = hits
        .into_iter()
        .filter(|&i| (category.is_empty() || &assets[i].category == category) && (group.is_empty() || &assets[i].group == group))
        .collect();
    st.shown.key = Some(key);
    st.shown.assets = assets;
}

fn sources(ui: &mut egui::Ui, st: &mut AssetBrowserState, theme: &Theme) {
    let gap = ui.spacing().item_spacing.x;
    let size = vec2((ui.available_width() - 2.0 * gap) / 3.0, ui.spacing().interact_size.y + 2.0);
    ui.horizontal(|ui| {
        for source in Source::ALL {
            let button = egui::Button::selectable(st.source == source, source.label()).min_size(size);
            if ui.add(button).on_hover_text(source.hint()).clicked() {
                st.source = source;
                st.status = Message::default();
                ui.ctx().request_repaint();
            }
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().id_salt(("asset-categories", st.source as usize)).min_scrolled_height(0.0).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let current = st.places[st.source as usize].clone();
        let mut chosen = None;
        if row(ui, t!("All"), st.shown.total, 0, None, current.0.is_empty(), theme).0 {
            chosen = Some(Place::default());
        }
        for (category, (count, groups)) in &st.shown.tree {
            let open = st.expanded.contains(category);
            let caret = (!groups.is_empty()).then_some(open);
            let (clicked, toggled) = row(ui, category, *count, 0, caret, current.0 == *category && current.1.is_empty(), theme);
            if toggled || (clicked && !open) {
                if !st.expanded.remove(category) {
                    st.expanded.insert(category.clone());
                }
            }
            if clicked {
                chosen = Some((category.clone(), String::new()));
            }
            for (group, count) in groups.iter().filter(|_| open) {
                if row(ui, group, *count, 1, None, current.0 == *category && current.1 == *group, theme).0 {
                    chosen = Some((category.clone(), group.clone()));
                }
            }
        }
        if let Some(place) = chosen {
            st.places[st.source as usize] = place;
            ui.ctx().request_repaint();
        }
    });
}

/// Zeile im Kategorienbaum: (Zeile angeklickt, Pfeil angeklickt).
fn row(ui: &mut egui::Ui, label: &str, count: usize, indent: usize, caret: Option<bool>, selected: bool, theme: &Theme) -> (bool, bool) {
    let (rect, resp) = widgets::list_row(ui, 24.0, selected, egui::Color32::TRANSPARENT, theme);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
    let left = rect.left() + 4.0 + indent as f32 * 16.0;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    if let Some(open) = caret {
        let icon = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
        ui.painter().text(egui::pos2(left + 6.0, rect.center().y), egui::Align2::CENTER_CENTER, icon, small.clone(), theme.text_weak.c());
    }
    let number = ui.painter().text(rect.right_center() - vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, count.to_string(), small, theme.text_weak.c());
    let text = elided(ui, label, &font, theme.text.c(), number.left() - left - 22.0, 1);
    ui.painter().galley(egui::pos2(left + 16.0, rect.center().y - text.size().y / 2.0), text, theme.text.c());
    let on_caret = caret.is_some() && resp.interact_pointer_pos().is_some_and(|p| p.x < left + 14.0);
    (resp.clicked() && !on_caret, resp.clicked() && on_caret)
}

fn elided(ui: &egui::Ui, text: &str, font: &egui::FontId, color: egui::Color32, width: f32, rows: usize) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font.clone(), color, width);
    if rows > 1 {
        job.halign = egui::Align::Center;
    }
    job.wrap = egui::text::TextWrapping { max_width: width.max(0.0), max_rows: rows, break_anywhere: rows == 1, ..Default::default() };
    ui.fonts_mut(|f| f.layout_job(job))
}

fn header(ui: &mut egui::Ui, st: &mut AssetBrowserState, open: Option<&OpenMap>) {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if st.source != Source::Basegame && ui.button(icons::ARROWS_CLOCKWISE).on_hover_text(t!("Read folder and thumbnails again")).clicked() {
            st.refresh = true;
        }
        let folder = match st.source {
            Source::Basegame => None,
            Source::Mod => open.and_then(|o| o.map.path()).and_then(asset_catalog::project_dir),
            Source::Folder => Some(st.settings.folder.clone()),
        };
        if let Some(folder) = folder {
            if ui.button(icons::FOLDER_OPEN).on_hover_text(t!("Open in Explorer\n{}", folder.display())).clicked() {
                if let Err(e) = open_folder(&folder) {
                    st.status.fail(format!("{}: {e}", folder.display()));
                }
            }
        }
        if st.source == Source::Folder && ui.button(t!("{} Choose folder…", icons::FOLDER)).on_hover_text(st.settings.folder.display().to_string()).clicked() {
            let dialog = crate::file_dialog::with_dir(crate::file_dialog::FileDialog::new().set_title(t!("Choose asset folder")), &st.settings.folder);
            if let Some(dir) = dialog.pick_folder() {
                st.settings.folder = dir;
                st.settings_changed = true;
            }
        }
        ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(t!("{} Search, e.g. bench, fence or Fendt", icons::MAGNIFYING_GLASS)).desired_width(f32::INFINITY));
    });
}

fn open_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if crate::background::blocked("Explorer") {
        return Ok(());
    }
    std::process::Command::new("explorer").arg(crate::file_dialog::native_dir(dir)).spawn().map(|_| ())
}

fn thumb(ctx: &egui::Context, thumbs: &mut Thumbs, asset: &Asset, paths: &scene::PathConfig) -> Thumb {
    let (file, image, paths) = (asset.file.clone(), asset.image.clone(), paths.clone());
    // Büsche einer Sammeldatei haben je ein eigenes Bild; ohne Bild zeigt die Kachel nur das Symbol.
    let single = asset.node.is_none();
    thumbs.get(ctx, Path::new(&asset.id()).join(image.as_deref().and_then(Path::file_name).unwrap_or_default()).as_path(), move |_| {
        image.and_then(|p| crate::asset_preview::image(&p)).or_else(|| single.then(|| crate::asset_preview::render(&file, &paths)).flatten())
    })
}

fn tiles(ui: &mut egui::Ui, st: &mut AssetBrowserState, slot: &mut AssetDrop, mut open: Option<&mut OpenMap>, theme: &Theme) {
    let listing = &st.lists[st.source as usize];
    let assets = st.shown.assets.clone();
    if st.shown.tiles.is_empty() {
        let place = &mut st.places[st.source as usize];
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            let text = if listing.rx.is_some() {
                t!("Reading …")
            } else if !assets.is_empty() {
                t!("Nothing found")
            } else {
                match st.source {
                    Source::Basegame => t!("No game files found. The game folder is set in the settings."),
                    Source::Mod if listing.key.is_none() => t!("Save the I3D first. Then the i3ds from its folder appear here."),
                    Source::Mod => t!("There are no other i3ds in the mod yet. “Save selection…” creates a prefab."),
                    Source::Folder => t!("The asset folder is empty. Put i3ds into it or save a selection there."),
                }
            };
            ui.label(RichText::new(text).color(theme.text_weak.c()));
            if st.shown.total > 0 && !place.0.is_empty() && ui.button(t!("{} Show matches in all categories", st.shown.total)).clicked() {
                *place = Place::default();
            }
        });
        return;
    }
    let paths = open.as_deref().map(|o| o.map.path_config().clone()).unwrap_or_default();
    let gap = 5.0;
    ui.spacing_mut().item_spacing = vec2(gap, gap);
    let width = ui.available_width() - ui.spacing().scroll.allocated_width();
    let per_row = ((width + gap) / (TILE.x + gap)).floor().max(1.0) as usize;
    let size = vec2((width - gap * (per_row - 1) as f32) / per_row as f32, TILE.y);
    let shown = std::mem::take(&mut st.shown.tiles);
    // Neue Kategorie oder Suche: wieder oben beginnen.
    let id = ("asset-tiles", st.source as usize, st.places[st.source as usize].clone(), st.search.clone());
    egui::ScrollArea::vertical().id_salt(id).min_scrolled_height(0.0).auto_shrink([false, false]).show_rows(ui, size.y, shown.len().div_ceil(per_row), |ui, range| {
        for r in range {
            ui.horizontal(|ui| {
                for &i in shown.iter().skip(r * per_row).take(per_row) {
                    tile(ui, st, slot, open.as_deref_mut(), &assets[i], size, &paths, theme);
                }
            });
        }
    });
    st.shown.tiles = shown;
}

#[allow(clippy::too_many_arguments)]
fn tile(ui: &mut egui::Ui, st: &mut AssetBrowserState, slot: &mut AssetDrop, open: Option<&mut OpenMap>, asset: &Asset, size: egui::Vec2, paths: &scene::PathConfig, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    #[cfg(test)]
    st.first_tile.get_or_insert(rect);
    // Eigene ID: Beim Scrollen während des Ziehens bleibt die Kachel dieselbe.
    let id = asset.id();
    let resp = ui.interact(rect, ui.id().with(("asset", &id, &asset.name)), egui::Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &asset.name));
    let selected = st.selected.as_deref() == Some(id.as_str());
    let fill = if selected {
        theme.selection_fill(theme.bg_panel)
    } else if resp.hovered() {
        theme.widget_hover.c().gamma_multiply(0.6)
    } else {
        theme.bg_input.c().gamma_multiply(0.35)
    };
    ui.painter().rect_filled(rect, theme.compact_radius(), fill);
    let image = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 6.0 + IMAGE / 2.0), egui::Vec2::splat(IMAGE));
    let state = thumb(ui.ctx(), &mut st.thumbs, asset, paths);
    let texture = if let Thumb::Ready(id) = state { Some(id) } else { None };
    match texture {
        Some(id) => {
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(id, image, uv, egui::Color32::WHITE);
        }
        None => {
            let icon = if state == Thumb::Pending { icons::HOURGLASS } else { icons::CUBE };
            ui.painter().text(image.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(30.0), theme.text_weak.c());
        }
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text = elided(ui, &asset.name, &font, theme.text.c(), size.x - 8.0, 2);
    // Zentriert gesetzter Text wird an seiner Mitte ausgerichtet.
    ui.painter().galley(egui::pos2(rect.center().x, image.bottom() + 3.0), text, theme.text.c());

    if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
        st.selected = Some(id);
    }
    if resp.drag_started() && open.is_some() {
        let mut bounds = widgets::Background::default();
        let (file, paths) = (asset.file.clone(), paths.clone());
        // Bei einem Node aus einer Sammeldatei wären es die Ausmaße der ganzen Sammlung.
        if asset.node.is_none() {
            bounds.start("asset-bounds", move || crate::asset_preview::bounds(&file, &paths));
        }
        slot.drag = Some(AssetDrag {
            asset: asset.clone(),
            reference: st.settings.reference,
            pos: egui::Pos2::ZERO,
            window: ui.ctx().viewport_id(),
            over_window: true,
            released: false,
            image: texture,
            bounds,
            target: None,
        });
    }
    let place = if asset.group.is_empty() { asset.category.clone() } else { format!("{} › {}", asset.category, asset.group) };
    let resp = if slot.drag.is_none() {
        resp.on_hover_text(t!("{}\n{place}\n{}\n\nDrag into the scene or double-click", asset.name, paths.to_i3d_filename(Path::new(""), &asset.file)))
    } else {
        resp
    };
    let insert_now = resp.double_clicked();
    let has_map = open.is_some();
    let mut chosen = insert_now;
    resp.context_menu(|ui| {
        if ui.add_enabled(has_map, egui::Button::new(t!("{} Insert at view center", icons::PLUS))).clicked() {
            chosen = true;
            ui.close();
        }
        if ui.button(t!("{} Copy path", icons::COPY)).clicked() {
            ui.ctx().copy_text(paths.to_i3d_filename(Path::new(""), &asset.file));
            ui.close();
        }
        if ui.button(t!("{} Show in Explorer", icons::FOLDER_OPEN)).clicked() {
            if let Err(e) = open_folder(asset.file.parent().unwrap_or(Path::new(""))) {
                st.status.fail(e.to_string());
            }
            ui.close();
        }
    });
    if let (true, Some(o)) = (chosen, open) {
        insert_at_center(ui.ctx(), st, o, asset);
    }
}

fn insert_at_center(ctx: &egui::Context, st: &mut AssetBrowserState, o: &mut OpenMap, asset: &Asset) {
    let point = view_center(o);
    match insert(o, asset, st.settings.reference, point) {
        Ok(text) => st.status.ok(text),
        Err(text) => st.status.fail(text),
    }
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

/// Mausposition und Loslassen an den Viewport weitergeben.
fn track_drag(ctx: &egui::Context, slot: &mut AssetDrop, theme: &Theme) {
    let Some(drag) = slot.drag.as_mut().filter(|d| !d.released) else { return };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ctx.stop_dragging();
        slot.drag = None;
        return;
    }
    let (pointer, down, size) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.content_rect()));
    if let Some(p) = pointer {
        drag.pos = p + window_origin(ctx);
        drag.over_window = size.contains(p);
    }
    drag.released = !down;
    if drag.over_window && down {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        drag.paint_ghost(ctx, theme);
    }
    ctx.request_repaint();
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

fn footer(ui: &mut egui::Ui, st: &mut AssetBrowserState, open: Option<&mut OpenMap>, theme: &Theme) {
    let height = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let selected = st.selected.as_ref().and_then(|id| st.lists[st.source as usize].assets.iter().find(|a| &a.id() == id)).cloned();
        let button = theme.primary_button(t!("Insert")).min_size(vec2(FOOTER_BUTTON, 0.0));
        let clicked = ui
            .add_enabled(selected.is_some() && open.is_some(), button)
            .on_hover_text(t!("Insert in the middle of the viewport. Drag it to place it at a specific spot."))
            .clicked();
        let has_selection = open.as_ref().is_some_and(|o| !o.map.selection.is_empty());
        let save = ui
            .add_enabled(has_selection, egui::Button::new(t!("Save selection…")).min_size(vec2(FOOTER_BUTTON, 0.0)))
            .on_hover_text(t!("Save selected objects as a prefab in the mod or in the asset folder"))
            .on_disabled_hover_text(t!("Select objects in the scene first"))
            .clicked();
        if let Some(o) = open {
            if let (true, Some(asset)) = (clicked, &selected) {
                insert_at_center(ui.ctx(), st, o, asset);
            }
            if save {
                save_selection(st, o);
            }
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let hint = t!("On: the I3D links to the file, changes to it apply everywhere. Off: the objects are copied into the I3D and can be edited there.");
            if ui.checkbox(&mut st.settings.reference, t!("As reference")).on_hover_text(hint).changed() {
                st.settings_changed = true;
            }
            ui.add_space(8.0);
            let count = t!("{} Asset(s)", st.shown.tiles.len());
            st.status.show_in_footer(ui, theme, &count);
        });
    });
}

fn save_selection(st: &mut AssetBrowserState, o: &OpenMap) {
    let map = &o.map;
    let nodes = map.top_level(map.selection.nodes());
    let Some(&first) = nodes.first() else { return };
    let project = map.path().and_then(asset_catalog::project_dir);
    let dir = match (st.source, map.path()) {
        (Source::Folder, _) | (_, None) => st.settings.folder.clone(),
        _ => map.base_dir().join(asset_catalog::PREFAB_DIR),
    };
    // Der Dialog öffnet nur vorhandene Ordner.
    if let Err(e) = std::fs::create_dir_all(&dir) {
        st.status.fail(format!("{}: {e}", dir.display()));
        return;
    }
    let name: String = map.name(first).chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let dialog = crate::file_dialog::FileDialog::new().set_title(t!("Save selection as asset")).add_filter("I3D", &["i3d"]).set_file_name(format!("{name}.i3d"));
    let Some(file) = crate::file_dialog::with_dir(dialog, &dir).save_file() else { return };
    match map.save_asset(&nodes, &file) {
        Ok(saved) => {
            st.status.ok(t!("{} object(s) saved: {}", nodes.len(), saved.display()));
            st.source = if project.is_some_and(|p| scene::paths::contains(&p, &saved)) { Source::Mod } else { Source::Folder };
            st.selected = None;
            st.refresh = true;
        }
        Err(e) => st.status.fail(t!("Not saved: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bug: Der Wechsel der Quelle zeichnete im selben Bild die alten Treffer mit der neuen, leeren Liste (Absturz).
    #[test]
    fn switching_the_source_with_tiles_on_screen_does_not_crash() {
        let dir = crate::references::tests::temp_dir("asset-source");
        std::fs::write(dir.join("tor.i3d"), "<i3D/>").unwrap();
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut st = AssetBrowserState::with_settings(AssetSettings { folder: dir.clone(), reference: true });
        st.show_folder();
        let mut slot = AssetDrop::default();
        let mut frame = |st: &mut AssetBrowserState, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 500.0)));
            let _ = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |root| ui(root, st, &mut slot, None, &theme));
        };
        let start = std::time::Instant::now();
        while st.first_tile().is_none() {
            assert!(start.elapsed().as_secs() < 10);
            frame(&mut st, Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Mitte der Quellenleiste: „Mod“
        let pos = egui::pos2(6.0 + (LIST_WIDTH - 14.0) / 2.0, 18.0);
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&mut st, vec![egui::Event::PointerMoved(pos)]);
        frame(&mut st, vec![button(true)]);
        frame(&mut st, vec![button(false)]);
        assert_eq!(st.source, Source::Mod);
        frame(&mut st, Vec::new());
        assert!(st.shown.tiles.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
