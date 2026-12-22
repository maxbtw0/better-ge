//! Fenster „Ground Textures“ (Kategorie Map): Bodentexturen des Terrains anzeigen, hinzufügen (aus Dateien oder aus
//! dem Basegame), Texturen tauschen, Einstellungen bearbeiten und löschen.
//!
//! Links die Liste der Bodentexturen (CombinedLayer mit ihren Varianten, einzelne Layer), rechts die Details der
//! gewählten oder die Basegame-Galerie. Jede Änderung wirkt sofort (Undo wie überall); Logik in
//! `scene::ground_textures`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::ground_textures::{template_from_diffuse, GroundTemplate, GroundTexture, LAYER_FILE_ATTRS};
use scene::{Command, LayerAttributeKind, MapDocument, TerrainLayers};

use super::OpenMap;
use crate::dialog::{bar, dialog, Kind};
use crate::theme::Theme;

/// Kantenlänge der Vorschaubilder (Mip-Stufe ≤ dieser Größe).
const THUMB: u32 = 128;
/// Breite der Liste links.
const LIST_WIDTH: f32 = 250.0;
/// Beschriftungsspalte der Einstellungen.
const LABEL_WIDTH: f32 = 190.0;
/// Kachel der Basegame-Galerie.
const TILE: f32 = 104.0;
/// Vorschau in der Texturtabelle.
const SLOT: f32 = 40.0;
/// Mindestbreite der Buttons in Fußleisten.
const FOOTER_BUTTON: f32 = 96.0;

/// Zahlen-Einstellungen der `<Layer>` (Attribut, Beschriftung, Standard, Schrittweite, Bereich, Tooltip).
const NUMBER_ATTRS: [(&str, &str, f32, f64, (f64, f64), &str); 8] = [
    ("unitSize", "Kachelgröße (m)", 1.0, 0.05, (0.01, 100.0), "unitSize: Fläche, über die sich die Textur einmal wiederholt."),
    ("blendContrast", "Übergangskontrast", 0.2, 0.005, (0.0, 1.0), "blendContrast: höher = härtere Übergänge zu Nachbartexturen (nach der Height im Diffuse-Alpha)."),
    ("displacementMaxHeight", "Displacement-Höhe (m)", 0.0, 0.005, (0.0, 2.0), "displacementMaxHeight: wie weit die Displacement-Map die Geometrie nahe der Kamera anhebt."),
    ("porosityAtZeroRoughness", "Porosität glatt", 0.9, 0.005, (0.0, 1.0), "porosityAtZeroRoughness: wie stark glatte Stellen bei Regen Wasser aufnehmen (dunkler werden)."),
    ("porosityAtFullRoughness", "Porosität rau", 1.0, 0.005, (0.0, 1.0), "porosityAtFullRoughness: wie stark raue Stellen bei Regen Wasser aufnehmen."),
    ("firmness", "Festigkeit", 1.0, 0.005, (0.0, 1.0), "firmness: Tragfähigkeit für Reifen (weniger = Fahrzeuge sinken ein, Spuren)."),
    ("viscosity", "Viskosität", 1.0, 0.005, (0.0, 1.0), "viscosity: Rollwiderstand des Bodens."),
    ("firmnessWet", "Festigkeit nass", 1.0, 0.005, (0.0, 1.0), "firmnessWet: Tragfähigkeit bei Nässe."),
];

/// Ein Vorschaubild im Cache.
enum Thumb {
    Pending,
    Ready(egui::TextureHandle),
    Missing,
}

type ThumbResult = (PathBuf, Option<(usize, usize, Vec<u8>)>);

/// Vorschaubilder der Texturen (kleinste Mip-Stufe ≤ [`THUMB`], im Hintergrund dekodiert, Alpha deckend).
struct Thumbs {
    map: HashMap<PathBuf, Thumb>,
    tx: Sender<ThumbResult>,
    rx: Receiver<ThumbResult>,
}

impl Default for Thumbs {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { map: HashMap::new(), tx, rx }
    }
}

impl Thumbs {
    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((path, img)) = self.rx.try_recv() {
            let t = match img {
                Some((w, h, px)) => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
                    Thumb::Ready(ctx.load_texture(format!("ground-thumb-{}", path.display()), img, egui::TextureOptions::LINEAR))
                }
                None => Thumb::Missing,
            };
            self.map.insert(path, t);
        }
    }

    fn pending(&self) -> bool {
        self.map.values().any(|t| matches!(t, Thumb::Pending))
    }

    fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureId> {
        match self.map.get(path) {
            Some(Thumb::Ready(t)) => Some(t.id()),
            Some(_) => None,
            None => {
                self.map.insert(path.to_path_buf(), Thumb::Pending);
                let (tx, ctx, p) = (self.tx.clone(), ctx.clone(), path.to_path_buf());
                crate::workers().spawn(move || {
                    let r = load_thumb(&p);
                    let _ = tx.send((p, r));
                    ctx.request_repaint();
                });
                None
            }
        }
    }
}

fn load_thumb(p: &Path) -> Option<(usize, usize, Vec<u8>)> {
    use render::assets;
    let r = assets::resolve_texture_path(p)?;
    let t = assets::load_texture(&r, &assets::LoadOptions { max_size: THUMB }).ok()?;
    let mut px = t.decode_level(0).ok()?;
    // Alpha der Diffuse ist die Blend-Höhe, nicht Transparenz
    px.chunks_exact_mut(4).for_each(|c| c[3] = 255);
    let (w, h) = t.mip_size(0);
    Some((w as usize, h as usize, px))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Details,
    /// Basegame-Galerie: neue Bodentextur hinzufügen.
    AddGame,
    /// Basegame-Galerie: Texturen der gewählten Bodentextur tauschen.
    Swap,
}

/// Offener Lösch-Dialog.
struct DeleteDialog {
    name: String,
    layers: Vec<usize>,
    used: u64,
    /// Ersatz (Name der Bodentextur).
    target: Option<String>,
    pos: Option<egui::Pos2>,
}

#[derive(Default)]
pub struct GroundTexturesState {
    search: String,
    only_unused: bool,
    /// Name der gewählten Bodentextur.
    selected: Option<String>,
    view: View,
    show_existing: bool,
    catalog: Option<Vec<GroundTemplate>>,
    catalog_rx: Option<Receiver<Vec<GroundTemplate>>>,
    thumbs: Thumbs,
    /// (Dokument-Revision, Texel je Layer, Texel gesamt)
    usage: Option<(u64, Vec<u64>, u64)>,
    delete: Option<DeleteDialog>,
    /// Name im Bearbeitungsfeld (Original, Text).
    rename: Option<(String, String)>,
    /// Letzter Ordner von „Aus Dateien…“.
    file_dir: Option<PathBuf>,
    status: Option<(String, bool)>,
}

impl GroundTexturesState {
    /// Andere Map geöffnet.
    pub fn reset(&mut self) {
        let catalog = self.catalog.take();
        *self = Self { catalog, file_dir: self.file_dir.take(), ..Default::default() };
    }

    fn ok(&mut self, msg: String) {
        tracing::info!(success = true, "{msg}");
        self.status = Some((msg, true));
    }

    fn fail(&mut self, msg: String) {
        tracing::error!("{msg}");
        self.status = Some((msg, false));
    }
}

/// Anteil an der Terrainfläche als Text.
fn percent(n: u64, total: u64) -> String {
    let p = n as f64 * 100.0 / total.max(1) as f64;
    if n > 0 && p < 0.1 { "< 0,1 %".into() } else { format!("{p:.1} %").replace('.', ",") }
}

pub fn ui(ui: &mut egui::Ui, st: &mut GroundTexturesState, open: Option<&mut OpenMap>, theme: &Theme) {
    st.thumbs.pump(ui.ctx());
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    let map = &mut o.map;
    let Some(layers) = map.terrain_layers() else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Die Map hat kein Terrain.").weak()));
        return;
    };
    if let Some(rx) = &st.catalog_rx {
        if let Ok(c) = rx.try_recv() {
            st.catalog = Some(c);
            st.catalog_rx = None;
        }
    }
    refresh_usage(st, map);
    let groups = layers.ground_textures();
    if st.selected.as_ref().is_none_or(|s| !groups.iter().any(|g| &g.name == s)) {
        st.selected = groups.first().map(|g| g.name.clone());
    }
    let loading = map.terrain_weights().is_none() && !layers.layers.is_empty();

    delete_dialog(ui.ctx(), st, map, &layers, &groups, theme);

    egui::Panel::left(egui::Id::new("ground-textures-list"))
        .resizable(true)
        .default_size(LIST_WIDTH)
        .size_range(180.0..=420.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 8, top: 6, bottom: 6 }))
        .show(ui, |ui| list(ui, st, map, &layers, &groups, loading, theme));
    egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 6, top: 6, bottom: 6 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match st.view {
            View::Details => details(ui, st, map, &layers, &groups, loading, theme),
            View::AddGame | View::Swap => gallery(ui, st, map, &layers, &groups, theme),
        }
    });
    if st.thumbs.pending() || st.catalog_rx.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Nutzung neu zählen, wenn sich das Dokument geändert hat (nicht während eines Pinselstrichs).
fn refresh_usage(st: &mut GroundTexturesState, map: &MapDocument) {
    let rev = map.content_revision();
    if st.usage.as_ref().is_some_and(|u| u.0 == rev) || map.in_stroke() {
        return;
    }
    st.usage = map.terrain_layer_usage().map(|u| {
        let total = map.terrain_weights().map_or(1, |p| (p.width * p.height) as u64);
        (rev, u, total)
    });
}

fn group_usage(st: &GroundTexturesState, g: &GroundTexture) -> Option<u64> {
    st.usage.as_ref().map(|(_, u, _)| g.layers.iter().map(|&l| u.get(l).copied().unwrap_or(0)).sum())
}

fn total_texels(st: &GroundTexturesState) -> u64 {
    st.usage.as_ref().map_or(1, |u| u.2)
}

/// Pfad des ersten Diffuse einer Bodentextur.
fn group_diffuse<'a>(layers: &'a TerrainLayers, g: &GroundTexture) -> Option<&'a Path> {
    g.layers.iter().find_map(|&l| layers.layers[l].detail.as_deref())
}

fn thumb(ui: &mut egui::Ui, st: &mut GroundTexturesState, path: Option<&Path>, size: f32, sense: egui::Sense, theme: &Theme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), sense);
    let tex = path.and_then(|p| st.thumbs.get(ui.ctx(), p));
    let radius = theme.compact_radius();
    match tex {
        Some(id) => {
            egui::Image::new((id, rect.size())).corner_radius(radius).paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, radius, theme.bg_input.c());
            let missing = path.is_some_and(|p| matches!(st.thumbs.map.get(p), Some(Thumb::Missing)));
            let (icon, color) = match (path, missing) {
                (None, _) => ("–", theme.text_weak.c()),
                (Some(_), true) => (icons::WARNING, theme.warn.c()),
                (Some(_), false) => (icons::HOURGLASS, theme.text_weak.c()),
            };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(14.0), color);
        }
    }
    if sense.senses_click() && resp.hovered() {
        ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.5, theme.accent.c()), egui::StrokeKind::Inside);
    }
    resp
}

// ------------------------------------------------------------------ Liste

fn list(ui: &mut egui::Ui, st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, groups: &[GroundTexture], loading: bool, theme: &Theme) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    let h = ui.spacing().interact_size.y + 2.0;
    ui.horizontal(|ui| {
        let files = ui
            .add_enabled(!loading, egui::Button::new(format!("{} Aus Dateien…", icons::FOLDER_OPEN)).min_size(vec2(half, h)))
            .on_hover_text("Diffuse-Datei wählen; Normal, Height, Displacement und weitere Varianten (01–04) daneben werden mit übernommen.")
            .on_disabled_hover_text("Weight-Maps werden noch geladen");
        if files.clicked() {
            add_from_files(st, map);
        }
        let on = st.view == View::AddGame;
        let game = ui
            .add(egui::Button::selectable(on, format!("{} Aus Basegame…", icons::GAME_CONTROLLER)).min_size(vec2(half, h)))
            .on_hover_text("Bodentexturen der Basegame-Maps (mapUS, mapEU, mapAS) mit allen Einstellungen");
        if game.clicked() {
            st.view = if on { View::Details } else { View::AddGame };
            start_catalog(st, map);
        }
    });
    ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(format!("{} Suchen", icons::MAGNIFYING_GLASS)).desired_width(f32::INFINITY));
    let unused: Vec<&GroundTexture> = groups.iter().filter(|g| group_usage(st, g) == Some(0)).collect();
    let mut label = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    label.append("Nur unbenutzte", 0.0, egui::TextFormat::simple(font.clone(), theme.text.c()));
    let count = if st.usage.is_some() { unused.len().to_string() } else { "…".into() };
    label.append(&count, 6.0, egui::TextFormat::simple(font, if unused.is_empty() { theme.text_weak.c() } else { theme.warn.c() }));
    ui.add_enabled(st.usage.is_some(), egui::Checkbox::new(&mut st.only_unused, label))
        .on_hover_text("Bodentexturen, die nirgends auf dem Terrain liegen (Löschen spart Weight-Maps und Speicher)")
        .on_disabled_hover_text("Weight-Maps werden noch geladen");
    ui.separator();
    let needle = st.search.to_lowercase();
    let shown: Vec<&GroundTexture> = groups
        .iter()
        .filter(|g| needle.is_empty() || g.name.to_lowercase().contains(&needle) || g.layers.iter().any(|&l| layers.layers[l].name.to_lowercase().contains(&needle)))
        .filter(|g| !st.only_unused || group_usage(st, g) == Some(0))
        .collect();
    egui::ScrollArea::vertical().id_salt("ground-list").auto_shrink([false, false]).show(ui, |ui| {
        if shown.is_empty() {
            ui.label(RichText::new(if groups.is_empty() { "Noch keine Bodentexturen" } else { "Nichts gefunden" }).color(theme.text_weak.c()));
        }
        for g in shown {
            let selected = st.selected.as_deref() == Some(g.name.as_str()) && st.view != View::AddGame;
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::click());
            let fill = if selected {
                theme.selection_fill(theme.bg_panel)
            } else if resp.hovered() {
                theme.widget_hover.c().gamma_multiply(0.6)
            } else {
                egui::Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, theme.compact_radius(), fill);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(4.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            thumb(&mut child, st, group_diffuse(layers, g), 40.0, egui::Sense::hover(), theme);
            child.add_space(4.0);
            child.vertical(|ui| {
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(&g.name).color(theme.text_strong.c())).truncate().selectable(false));
                let n = g.layers.len();
                let mut sub = format!("{n} Layer");
                let color = match group_usage(st, g) {
                    Some(0) => {
                        sub.push_str(" · unbenutzt");
                        theme.warn.c()
                    }
                    Some(u) => {
                        sub.push_str(&format!(" · {}", percent(u, total_texels(st))));
                        theme.text_weak.c()
                    }
                    None => theme.text_weak.c(),
                };
                ui.add(egui::Label::new(RichText::new(sub).small().color(color)).truncate().selectable(false));
            });
            if resp.clicked() {
                st.selected = Some(g.name.clone());
                st.view = View::Details;
                st.rename = None;
            }
            resp.context_menu(|ui| {
                if ui.button(format!("{} Texturen tauschen…", icons::SWAP)).clicked() {
                    st.selected = Some(g.name.clone());
                    st.view = View::Swap;
                    start_catalog(st, map);
                    ui.close();
                }
                if ui.add_enabled(!loading, egui::Button::new(format!("{} Löschen…", icons::TRASH))).clicked() {
                    open_delete(st, g, groups, layers);
                    ui.close();
                }
            });
        }
    });
}

fn start_catalog(st: &mut GroundTexturesState, map: &MapDocument) {
    if st.catalog.is_some() || st.catalog_rx.is_some() {
        return;
    }
    let data = map.path_config().data_dir.clone();
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("ground-catalog".into()).spawn(move || {
        let _ = tx.send(scene::ground_textures::basegame_catalog(&data));
    });
    st.catalog_rx = Some(rx);
}

fn add_from_files(st: &mut GroundTexturesState, map: &mut MapDocument) {
    let mut d = rfd::FileDialog::new().add_filter("Diffuse-Textur", &["dds", "png"]).set_title("Diffuse der neuen Bodentextur wählen");
    if let Some(dir) = st.file_dir.clone().or_else(|| map.path().and_then(Path::parent).map(Path::to_path_buf)) {
        d = crate::file_dialog::with_dir(d, &dir);
    }
    let Some(picked) = d.pick_file() else { return };
    st.file_dir = picked.parent().map(Path::to_path_buf);
    let (paths, base) = (map.path_config().clone(), map.base_dir());
    let t = template_from_diffuse(&picked, &|p| paths.to_i3d_filename(&base, p));
    add_template(st, map, &t);
}

fn add_template(st: &mut GroundTexturesState, map: &mut MapDocument, t: &GroundTemplate) {
    match map.add_ground_texture(&t.to_new()) {
        Ok(added) => {
            let l = map.terrain_layers().unwrap_or_default();
            let name = l.ground_textures().into_iter().find(|g| g.layers.contains(&added[0])).map(|g| g.name).unwrap_or_else(|| t.name.clone());
            st.ok(format!("Bodentextur {name} hinzugefügt ({} Layer, leere Weight-Map(s) werden beim Speichern angelegt)", added.len()));
            st.selected = Some(name);
        }
        Err(e) => st.fail(format!("Bodentextur {} nicht hinzugefügt: {e}", t.name)),
    }
}

fn open_delete(st: &mut GroundTexturesState, g: &GroundTexture, groups: &[GroundTexture], layers: &TerrainLayers) {
    let used = group_usage(st, g).unwrap_or(0);
    // Vorschlag: Gruppe des Standard-Layers (Gras), sonst die meistgenutzte andere
    let others = groups.iter().filter(|o| o.name != g.name && !o.layers.is_empty());
    let fallback = layers.default_fallback().and_then(|f| others.clone().find(|o| o.layers.contains(&f)));
    let target = fallback.or_else(|| others.max_by_key(|o| group_usage(st, o).unwrap_or(0))).map(|o| o.name.clone());
    st.delete = Some(DeleteDialog { name: g.name.clone(), layers: g.layers.clone(), used, target, pos: None });
}

// ------------------------------------------------------------------ Details

/// Gruppe im Stil der Editor-Fenster (volle Breite, Titel, Rahmen).
fn group(ui: &mut egui::Ui, theme: &Theme, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme.bg_input.c().gamma_multiply(0.35))
        .stroke(egui::Stroke::new(1.0, theme.border.c()))
        .corner_radius(theme.control_radius())
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(RichText::new(title).strong());
            add(ui);
        });
}

/// Formularzeile: Beschriftung in der gemeinsamen Spalte, Eingabe füllt den Rest.
fn form_row<R>(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let h = ui.spacing().interact_size.y;
        let r = ui.add_sized([LABEL_WIDTH, h], egui::Label::new(RichText::new(label).weak()).truncate());
        if !hint.is_empty() {
            r.on_hover_text(hint);
        }
        ui.spacing_mut().interact_size.x = ui.available_width();
        add(ui)
    })
    .inner
}

#[allow(clippy::too_many_arguments)]
fn details(ui: &mut egui::Ui, st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, groups: &[GroundTexture], loading: bool, theme: &Theme) {
    let Some(g) = st.selected.as_ref().and_then(|s| groups.iter().find(|g| &g.name == s)).cloned() else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine Bodentextur gewählt. Über „Aus Dateien…“ oder „Aus Basegame…“ hinzufügen.").color(theme.text_weak.c()));
        return;
    };
    egui::Panel::bottom(egui::Id::new("ground-details-footer")).frame(bar(theme)).show(ui, |ui| {
        ui.horizontal(|ui| {
            match &st.status {
                Some((msg, ok)) => {
                    let c = if *ok { theme.text_weak.c() } else { theme.error.c() };
                    ui.add(egui::Label::new(RichText::new(msg).small().color(c)).truncate());
                }
                None => {
                    ui.label("");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let del = ui
                    .add_enabled(!loading, egui::Button::new(format!("{} Löschen…", icons::TRASH)).min_size(vec2(FOOTER_BUTTON, 0.0)))
                    .on_hover_text("Bodentextur mit ihren Layern und Weight-Maps löschen; ihre Fläche geht auf eine andere Textur über.")
                    .on_disabled_hover_text("Weight-Maps werden noch geladen");
                if del.clicked() {
                    open_delete(st, &g, groups, layers);
                }
                let swap = ui
                    .add(egui::Button::new(format!("{} Texturen tauschen…", icons::SWAP)).min_size(vec2(FOOTER_BUTTON, 0.0)))
                    .on_hover_text("Diffuse, Normal, Height und Displacement aus einer Basegame-Bodentextur übernehmen. Gemalte Flächen bleiben.");
                if swap.clicked() {
                    st.view = View::Swap;
                    start_catalog(st, map);
                }
            });
        });
    });
    egui::ScrollArea::vertical().id_salt("ground-details").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        name_row(ui, st, map, layers, &g, theme);
        textures_group(ui, st, map, layers, &g, theme);
        settings_group(ui, map, layers, &g, theme);
        group(ui, theme, "Nutzung", |ui| {
            let text = match group_usage(st, &g) {
                None => "Weight-Maps werden geladen…".to_string(),
                Some(0) => "Liegt nirgends auf dem Terrain.".to_string(),
                Some(u) => format!("Bedeckt {} des Terrains ({u} Texel).", percent(u, total_texels(st))),
            };
            ui.label(text);
            if let Some(f) = g.layers.iter().filter_map(|&l| layers.layers[l].weight.as_ref()).next() {
                ui.add(egui::Label::new(RichText::new(format!("Weight-Maps in {}", f.parent().unwrap_or(f).display())).small().color(theme.text_weak.c())).truncate());
            }
        });
    });
}

fn name_row(ui: &mut egui::Ui, st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, g: &GroundTexture, theme: &Theme) {
    if st.rename.as_ref().is_none_or(|r| r.0 != g.name) {
        st.rename = Some((g.name.clone(), g.name.clone()));
    }
    let (_, text) = st.rename.as_mut().expect("gesetzt");
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .font(egui::TextStyle::Heading)
            .desired_width(f32::INFINITY)
            .hint_text("Name"),
    );
    let kind = if g.combined.is_some() { format!("CombinedLayer mit {} Variante(n)", g.layers.len()) } else { "Einzelner Layer".into() };
    ui.label(RichText::new(kind).small().color(theme.text_weak.c()));
    if resp.lost_focus() {
        let new = scene::ground_textures::sanitize_name(text.trim());
        if new == g.name {
            st.rename = None;
            return;
        }
        let taken = layers.layers.iter().any(|l| l.name.eq_ignore_ascii_case(&new)) || layers.combined.iter().any(|c| c.name.eq_ignore_ascii_case(&new));
        if taken {
            st.fail(format!("Der Name {new} ist schon vergeben."));
            st.rename = None;
            return;
        }
        let node = match g.combined {
            Some(c) => layers.combined[c].node,
            None => layers.layers[g.layers[0]].node,
        };
        if let Some(node) = node {
            match map.execute(Command::SetAttribute { node, name: "name".into(), value: Some(new.clone()) }) {
                Ok(_) => {
                    st.ok(format!("Bodentextur {} in {new} umbenannt", g.name));
                    st.selected = Some(new);
                }
                Err(e) => st.fail(format!("Umbenennen fehlgeschlagen: {e}")),
            }
        }
        st.rename = None;
    }
}

fn textures_group(ui: &mut egui::Ui, st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, g: &GroundTexture, theme: &Theme) {
    group(ui, theme, "Texturen", |ui| {
        if let Some(c) = g.combined.map(|c| &layers.combined[c]) {
            form_row(ui, "Rauschfrequenz", "noiseFrequency: Größe der Flecken, in denen der GIANTS Editor beim Malen zwischen den Varianten wechselt.", |ui| {
                let mut v = c.noise_frequency;
                let r = ui.add(egui::DragValue::new(&mut v).speed(0.02).range(0.0..=100.0).max_decimals(3));
                if r.changed() {
                    if let Some(node) = c.node {
                        set_attr(map, &[node], "noiseFrequency", fmt(v), r.dragged(), "Rauschfrequenz");
                    }
                }
            });
        }
        let color_def = layers.attribute_defs.iter().position(|d| matches!(d.kind, LayerAttributeKind::Color));
        egui::Grid::new(("ground-layer-grid", &g.name)).num_columns(8).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label(RichText::new("Layer").small().color(theme.text_weak.c()));
            for (_, label) in LAYER_FILE_ATTRS {
                ui.label(RichText::new(if label == "Displacement" { "Displ." } else { label }).small().color(theme.text_weak.c()));
            }
            ui.label(RichText::new(if color_def.is_some() { "Farbe" } else { "" }).small().color(theme.text_weak.c()));
            ui.label("");
            ui.end_row();
            for &li in &g.layers {
                let l = &layers.layers[li];
                let Some(node) = l.node else { continue };
                ui.add(egui::Label::new(&l.name).truncate()).on_hover_text(&l.name);
                let paths = [&l.detail, &l.normal, &l.height, &l.displacement];
                for ((attr, label), path) in LAYER_FILE_ATTRS.iter().zip(paths) {
                    let r = thumb(ui, st, path.as_deref(), SLOT, egui::Sense::click(), theme);
                    let file = map.attr(node, attr).and_then(|v| v.trim().parse::<u32>().ok()).and_then(|id| map.file(id)).map(|f| f.filename.clone());
                    let r = r.on_hover_text(match &file {
                        Some(f) => format!("{label}: {f}\nKlick: andere Datei wählen · Rechtsklick: entfernen"),
                        None => format!("Kein {label}. Klick: Datei wählen"),
                    });
                    if r.clicked() {
                        if let Some(p) = pick_texture(st, map, path.as_deref()) {
                            let name = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                            run(st, map.execute(Command::SetFileRef { node, attr: (*attr).into(), filename: Some(name) }), &format!("{label} von {} geändert", l.name));
                        }
                    }
                    r.context_menu(|ui| {
                        if ui.add_enabled(file.is_some() && *attr != "detailMapId", egui::Button::new(format!("{} {label} entfernen", icons::X))).clicked() {
                            run(st, map.execute(Command::SetFileRef { node, attr: (*attr).into(), filename: None }), &format!("{label} von {} entfernt", l.name));
                            ui.close();
                        }
                    });
                }
                match color_def {
                    Some(ci) => color_cell(ui, map, layers, node, ci),
                    None => {
                        ui.label("");
                    }
                }
                let removable = g.layers.len() > 1;
                let rm = ui
                    .add_enabled(removable && map.terrain_weights().is_some(), egui::Button::new(icons::TRASH).small())
                    .on_hover_text("Diese Variante löschen; ihre Fläche geht an die übrigen Varianten.")
                    .on_disabled_hover_text("Die letzte Variante wird über „Löschen…“ entfernt.");
                if rm.clicked() {
                    let others: Vec<usize> = g.layers.iter().copied().filter(|&o| o != li).collect();
                    match map.delete_ground_texture(&[li], &others) {
                        Ok(_) => st.ok(format!("Variante {} gelöscht", l.name)),
                        Err(e) => st.fail(format!("Variante {} nicht gelöscht: {e}", l.name)),
                    }
                }
                ui.end_row();
            }
        });
    });
}

/// Farbe (`float_linearRGB` im `attributes`-Wert) eines Layers.
fn color_cell(ui: &mut egui::Ui, map: &mut MapDocument, layers: &TerrainLayers, node: scene::NodeId, ci: usize) {
    let raw = map.attr(node, "attributes").unwrap_or_default();
    let mut parts = scene::split_layer_attributes(&layers.attribute_defs, &raw);
    let mut rgb = [parts[ci][0], parts[ci][1], parts[ci][2]];
    ui.horizontal(|ui| {
        let r = egui::widgets::color_picker::color_edit_button_rgb(ui, &mut rgb)
            .on_hover_text("color: Grundfarbe des Bodens (linear), z. B. für Partikel und Fernsicht.");
        let srgb = egui::Color32::from(egui::Rgba::from_rgb(rgb[0], rgb[1], rgb[2]));
        ui.label(RichText::new(format!("#{:02X}{:02X}{:02X}", srgb.r(), srgb.g(), srgb.b())).monospace().small());
        if r.changed() {
            parts[ci] = rgb.to_vec();
            let pointer = ui.input(|i| i.pointer.any_down());
            set_attr(map, &[node], "attributes", scene::join_layer_attributes(&parts), pointer, "Bodenfarbe");
        }
    });
}

fn settings_group(ui: &mut egui::Ui, map: &mut MapDocument, layers: &TerrainLayers, g: &GroundTexture, theme: &Theme) {
    let nodes: Vec<scene::NodeId> = g.layers.iter().filter_map(|&l| layers.layers[l].node).collect();
    let Some(&first) = nodes.first() else { return };
    let note = if nodes.len() > 1 { " Gilt für alle Varianten." } else { "" };
    group(ui, theme, "Einstellungen", |ui| {
        for (attr, label, default, speed, (lo, hi), hint) in NUMBER_ATTRS {
            let mut v = map.attr(first, attr).and_then(|s| s.trim().parse::<f32>().ok()).unwrap_or(default);
            let differs = nodes.iter().any(|&n| map.attr(n, attr) != map.attr(first, attr));
            let hint = format!("{hint}{note}{}", if differs { " Die Varianten haben unterschiedliche Werte (gezeigt: erste)." } else { "" });
            form_row(ui, label, &hint, |ui| {
                let r = ui.add(egui::DragValue::new(&mut v).speed(speed).range(lo..=hi).max_decimals(3));
                if r.changed() {
                    set_attr(map, &nodes, attr, fmt(v), r.dragged(), label);
                }
            });
        }
        // Weitere `<LayerAttribute>` (ohne Farbe, die steht je Variante bei den Texturen)
        let raw = map.attr(first, "attributes").unwrap_or_default();
        let parts = scene::split_layer_attributes(&layers.attribute_defs, &raw);
        for (k, def) in layers.attribute_defs.iter().enumerate() {
            let (label, hint) = attr_label(&def.name);
            let hint = format!("{hint}{note}");
            match &def.kind {
                LayerAttributeKind::Color => {}
                LayerAttributeKind::Float { min, max } => {
                    let mut v = parts[k][0];
                    form_row(ui, &label, &hint, |ui| {
                        let range = min.unwrap_or(-1e6) as f64..=max.unwrap_or(1e6) as f64;
                        let r = ui.add(egui::DragValue::new(&mut v).speed(0.01).range(range).max_decimals(3));
                        if r.changed() {
                            set_layer_attribute(map, &nodes, layers, k, v, r.dragged(), &label);
                        }
                    });
                }
                LayerAttributeKind::Enum(values) => {
                    let cur = parts[k][0] as i32;
                    let text = values.iter().find(|(_, v)| *v == cur).map_or_else(|| cur.to_string(), |(n, _)| surface_label(n));
                    form_row(ui, &label, &hint, |ui| {
                        let w = ui.available_width();
                        egui::ComboBox::from_id_salt(("ground-enum", k, first)).width(w).selected_text(text).show_ui(ui, |ui| {
                            for (n, v) in values {
                                if ui.selectable_label(*v == cur, surface_label(n)).clicked() && *v != cur {
                                    set_layer_attribute(map, &nodes, layers, k, *v as f32, false, &label);
                                }
                            }
                        });
                    });
                }
            }
        }
    });
}

/// Beschriftung und Tooltip bekannter `<LayerAttribute>`.
fn attr_label(name: &str) -> (String, String) {
    match name {
        "softness" => ("Weichheit".into(), "softness: wie weich der Boden für Fahrzeuge wirkt (0–1).".into()),
        "materialId" => ("Oberfläche".into(), "materialId: Oberflächenart für Geräusche, Partikel und Reifenspuren.".into()),
        "aiDriveCost" => ("KI-Fahrkosten".into(), "aiDriveCost: wie ungern Helfer über diesen Boden fahren (−1 = gesperrt).".into()),
        other => (other.to_string(), format!("LayerAttribute {other}")),
    }
}

fn surface_label(name: &str) -> String {
    let de = match name {
        "field" => "Feld",
        "dirt" => "Erde",
        "grass" => "Gras",
        "sand" => "Sand",
        "sound" => "Geräusch",
        "leaves" => "Laub",
        "gravel" => "Schotter",
        "asphalt" => "Asphalt",
        _ => return name.to_string(),
    };
    format!("{de} ({name})")
}

/// Einen Wert im `attributes` aller `nodes` setzen.
fn set_layer_attribute(map: &mut MapDocument, nodes: &[scene::NodeId], layers: &TerrainLayers, k: usize, v: f32, drag: bool, label: &str) {
    let cmds: Vec<Command> = nodes
        .iter()
        .map(|&n| {
            let mut parts = scene::split_layer_attributes(&layers.attribute_defs, &map.attr(n, "attributes").unwrap_or_default());
            parts[k] = vec![v];
            Command::SetAttribute { node: n, name: "attributes".into(), value: Some(scene::join_layer_attributes(&parts)) }
        })
        .collect();
    exec(map, cmds, drag, label);
}

fn set_attr(map: &mut MapDocument, nodes: &[scene::NodeId], attr: &str, value: String, drag: bool, label: &str) {
    let cmds = nodes.iter().map(|&n| Command::SetAttribute { node: n, name: attr.into(), value: Some(value.clone()) }).collect();
    exec(map, cmds, drag, label);
}

/// Ziehen: Transaktion bleibt offen, bis die Maus losgelassen wird (ein Undo-Schritt, die App schließt sie).
fn exec(map: &mut MapDocument, cmds: Vec<Command>, drag: bool, label: &str) {
    let r = if drag {
        map.begin_transaction(label);
        cmds.into_iter().try_for_each(|c| map.execute(c).map(|_| ()))
    } else {
        map.execute_all(label, cmds).map(|_| ())
    };
    if let Err(e) = r {
        tracing::error!("{label}: {e}");
    }
}

fn run<T>(st: &mut GroundTexturesState, r: Result<T, scene::SceneError>, msg: &str) {
    match r {
        Ok(_) => st.ok(msg.to_string()),
        Err(e) => st.fail(format!("{msg}: {e}")),
    }
}

fn fmt(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn pick_texture(st: &mut GroundTexturesState, map: &MapDocument, current: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().add_filter("Textur", &["dds", "png"]).set_title("Textur wählen");
    let start = current.and_then(Path::parent).filter(|d| d.is_dir()).map(Path::to_path_buf).or_else(|| st.file_dir.clone()).or_else(|| map.path().and_then(Path::parent).map(Path::to_path_buf));
    if let Some(dir) = start {
        d = crate::file_dialog::with_dir(d, &dir);
    }
    let p = d.pick_file()?;
    st.file_dir = p.parent().map(Path::to_path_buf);
    Some(p)
}

// ------------------------------------------------------------------ Basegame-Galerie

fn gallery(ui: &mut egui::Ui, st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, groups: &[GroundTexture], theme: &Theme) {
    let swap = st.view == View::Swap;
    let target = st.selected.clone().filter(|_| swap);
    ui.horizontal(|ui| {
        let title = match &target {
            Some(t) => format!("Texturen für {t} wählen"),
            None => "Aus dem Basegame hinzufügen".into(),
        };
        ui.label(RichText::new(title).strong().size(theme.font_size + 2.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(format!("{} Zurück", icons::ARROW_LEFT)).clicked() {
                st.view = View::Details;
            }
            if !swap {
                ui.checkbox(&mut st.show_existing, "Vorhandene zeigen").on_hover_text("Auch Bodentexturen zeigen, deren Diffuse schon in der Map ist");
            }
        });
    });
    ui.label(
        RichText::new(if swap {
            "Klick übernimmt Diffuse, Normal, Height und Displacement der Vorlage (je Variante). Gemalte Flächen und Einstellungen bleiben."
        } else {
            "Klick fügt die Bodentextur mit allen Varianten, Texturen und Einstellungen hinzu; leere Weight-Maps entstehen beim Speichern."
        })
        .small()
        .color(theme.text_weak.c()),
    );
    ui.separator();
    let Some(catalog) = st.catalog.clone() else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Basegame-Maps werden gelesen…");
        });
        return;
    };
    if catalog.is_empty() {
        ui.label(RichText::new(format!("Keine Basegame-Bodentexturen gefunden ({}).", map.path_config().data_dir.display())).color(theme.warn.c()));
        return;
    }
    // Diffuse, die schon in der Map sind
    let doc_diffuse: HashSet<String> = layers
        .layers
        .iter()
        .filter_map(|l| l.node)
        .filter_map(|n| map.attr(n, "detailMapId")?.trim().parse::<u32>().ok())
        .filter_map(|id| map.file(id).map(|f| f.filename.to_ascii_lowercase()))
        .collect();
    let needle = st.search.to_lowercase();
    let mut clicked: Option<GroundTemplate> = None;
    egui::ScrollArea::vertical().id_salt("ground-gallery").auto_shrink([false, false]).show(ui, |ui| {
        let mut sources: Vec<&str> = Vec::new();
        for t in &catalog {
            if !sources.contains(&t.source.as_str()) {
                sources.push(&t.source);
            }
        }
        for src in sources {
            let all: Vec<&GroundTemplate> = catalog.iter().filter(|t| t.source == src).collect();
            let shown: Vec<&GroundTemplate> = all
                .iter()
                .copied()
                .filter(|t| needle.is_empty() || t.name.to_lowercase().contains(&needle) || t.layers.iter().any(|l| l.name.to_lowercase().contains(&needle)))
                .filter(|t| swap || st.show_existing || !t.diffuse().is_some_and(|d| doc_diffuse.contains(&d.to_ascii_lowercase())))
                .collect();
            egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(8, 4)).corner_radius(theme.compact_radius()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("{src}  ({})", all.len())).strong());
            });
            if shown.is_empty() {
                let why = if needle.is_empty() { "Alle sind schon in der Map." } else { "Nichts gefunden." };
                ui.label(RichText::new(why).small().color(theme.text_weak.c()));
                ui.add_space(6.0);
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for t in shown {
                    let existing = t.diffuse().is_some_and(|d| doc_diffuse.contains(&d.to_ascii_lowercase()));
                    if tile(ui, st, map, t, existing, theme).clicked() {
                        clicked = Some(t.clone());
                    }
                }
            });
            ui.add_space(8.0);
        }
    });
    let Some(t) = clicked else { return };
    match target.and_then(|name| groups.iter().find(|g| g.name == name).cloned()) {
        Some(g) => {
            swap_textures(st, map, layers, &g, &t);
            st.view = View::Details;
        }
        None if swap => st.view = View::Details,
        None => add_template(st, map, &t),
    }
}

fn tile(ui: &mut egui::Ui, st: &mut GroundTexturesState, map: &MapDocument, t: &GroundTemplate, existing: bool, theme: &Theme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(TILE, TILE + 36.0), egui::Sense::click());
    let img = egui::Rect::from_min_size(rect.min, vec2(TILE, TILE));
    let path = t.diffuse().map(|d| map.resolve_path(d));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(img));
    thumb(&mut child, st, path.as_deref(), TILE, egui::Sense::hover(), theme);
    let stroke = if resp.hovered() { egui::Stroke::new(2.0, theme.accent.c()) } else { egui::Stroke::new(1.0, theme.border.c()) };
    ui.painter().rect_stroke(img, theme.compact_radius(), stroke, egui::StrokeKind::Inside);
    let font = egui::TextStyle::Small.resolve(ui.style());
    let name = ui.painter().layout(t.name.clone(), font.clone(), theme.text.c(), TILE);
    let name = if name.size().x > TILE {
        let mut job = egui::text::LayoutJob::simple_singleline(t.name.clone(), font.clone(), theme.text.c());
        job.wrap = egui::text::TextWrapping::truncate_at_width(TILE);
        ui.painter().layout_job(job)
    } else {
        name
    };
    ui.painter().galley(egui::pos2(rect.left(), img.bottom() + 3.0), name, theme.text.c());
    let sub = format!("{} Layer{}", t.layers.len(), if existing { " · vorhanden" } else { "" });
    ui.painter().text(egui::pos2(rect.left(), img.bottom() + 19.0), egui::Align2::LEFT_TOP, sub, font, theme.text_weak.c());
    resp.on_hover_text(format!(
        "{} ({})\n{}",
        t.name,
        t.source,
        t.layers.iter().map(|l| l.diffuse.as_deref().unwrap_or("–")).collect::<Vec<_>>().join("\n")
    ))
}

/// Dateien der Vorlage auf die Varianten von `g` übertragen (Variante i ← Vorlage i, überzählige ← letzte).
fn swap_textures(st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, g: &GroundTexture, t: &GroundTemplate) {
    let mut cmds = Vec::new();
    for (k, &li) in g.layers.iter().enumerate() {
        let Some(node) = layers.layers[li].node else { continue };
        let src = &t.layers[k.min(t.layers.len() - 1)];
        let files = [&src.diffuse, &src.normal, &src.height, &src.displacement];
        for ((attr, _), f) in LAYER_FILE_ATTRS.iter().zip(files) {
            let has = map.attr(node, attr).is_some();
            if f.is_some() || has {
                cmds.push(Command::SetFileRef { node, attr: (*attr).into(), filename: f.clone() });
            }
        }
    }
    let label = format!("Texturen von {} tauschen", g.name);
    run(st, map.execute_all(&label, cmds), &format!("Texturen von {} durch {} ({}) ersetzt", g.name, t.name, t.source));
}

// ------------------------------------------------------------------ Löschen

fn delete_dialog(ctx: &egui::Context, st: &mut GroundTexturesState, map: &mut MapDocument, layers: &TerrainLayers, groups: &[GroundTexture], theme: &Theme) {
    let Some(d) = st.delete.as_mut() else { return };
    let total = st.usage.as_ref().map_or(1, |u| u.2);
    let others: Vec<&GroundTexture> = groups.iter().filter(|g| g.name != d.name && !g.layers.is_empty()).collect();
    if d.target.as_ref().is_some_and(|t| !others.iter().any(|g| &g.name == t)) {
        d.target = None;
    }
    let mut confirm = false;
    let mut cancel = false;
    let size = vec2(460.0, if d.used > 0 { 300.0 } else { 230.0 });
    let ((), close) = dialog(ctx, "ground-delete", "Bodentextur löschen", size, &mut d.pos, Kind::Modal { dim: true }, theme, |ui| {
        egui::Panel::bottom(egui::Id::new("ground-delete-footer")).frame(bar(theme)).show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ready = d.used == 0 || d.target.is_some();
                let del = ui.add_enabled(ready, theme.primary_button(format!("{} Löschen", icons::TRASH)).min_size(vec2(FOOTER_BUTTON, 0.0)));
                if del.on_disabled_hover_text("Erst wählen, welche Textur die Fläche übernimmt").clicked() {
                    confirm = true;
                }
                if ui.add(egui::Button::new("Abbrechen").min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                    cancel = true;
                }
            });
        });
        egui::Frame::new().inner_margin(14).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let names: Vec<&str> = d.layers.iter().map(|&l| layers.layers[l].name.as_str()).collect();
            ui.label(format!("„{}“ wird mit {} Layer(n) gelöscht: {}.", d.name, names.len(), names.join(", ")));
            ui.label(RichText::new("Die Weight-Maps werden beim nächsten Speichern entfernt. Rückgängig mit Strg+Z.").small().color(theme.text_weak.c()));
            if d.used == 0 {
                ui.label(RichText::new("Die Textur liegt nirgends auf dem Terrain.").color(theme.text_weak.c()));
                return;
            }
            ui.label(format!("Sie bedeckt {} des Terrains. Diese Fläche übernimmt:", percent(d.used, total)));
            ui.horizontal(|ui| {
                ui.add_sized([110.0, ui.spacing().interact_size.y], egui::Label::new(RichText::new("Ersatz-Textur").weak()));
                let w = ui.available_width();
                let text = d.target.clone().unwrap_or_else(|| "– wählen –".into());
                egui::ComboBox::from_id_salt("ground-delete-target").width(w).height(360.0).selected_text(text).show_ui(ui, |ui| {
                    for g in &others {
                        let n = g.layers.len();
                        let label = if n > 1 { format!("{} ({n} Varianten)", g.name) } else { g.name.clone() };
                        ui.selectable_value(&mut d.target, Some(g.name.clone()), label);
                    }
                });
            });
            ui.label(RichText::new("Bei mehreren Varianten wird die Fläche wie beim Malen in Flecken aufgeteilt.").small().color(theme.text_weak.c()));
        });
    });
    if cancel || close {
        st.delete = None;
        return;
    }
    if !confirm {
        return;
    }
    let d = st.delete.take().expect("offen");
    let replacement: Vec<usize> = d.target.as_ref().and_then(|t| groups.iter().find(|g| &g.name == t)).map(|g| g.layers.clone()).unwrap_or_default();
    let replacement = if d.used == 0 { Vec::new() } else { replacement };
    match map.delete_ground_texture(&d.layers, &replacement) {
        Ok(moved) => {
            let to = d.target.clone().filter(|_| moved > 0).map(|t| format!(", {moved} Texel → {t}")).unwrap_or_default();
            st.ok(format!("Bodentextur {} gelöscht ({} Layer{to})", d.name, d.layers.len()));
            st.selected = d.target.or_else(|| groups.iter().find(|g| g.name != d.name).map(|g| g.name.clone()));
        }
        Err(e) => st.fail(format!("Bodentextur {} nicht gelöscht: {e}", d.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6"><Files><File fileId="1" filename="dem.png"/><File fileId="2" filename="data/grass01_weight.png"/>
<File fileId="3" filename="data/grass02_weight.png"/><File fileId="4" filename="data/rock_weight.png"/><File fileId="5" filename="tex/grass01_diffuse.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1"><Layers>
<LayerAttributes><LayerAttribute name="color" type="float_linearRGB"/><LayerAttribute name="materialId" type="enum" enumValues="field:0;dirt:1;grass:2;"/><LayerAttribute name="aiDriveCost" type="float" minValue="-1" maxValue="100"/></LayerAttributes>
<Layer name="grass01" detailMapId="5" weightMapId="2" unitSize="2" attributes="0.1 0.2 0.3 2 8"/><Layer name="grass02" weightMapId="3" unitSize="2" attributes="0.1 0.2 0.3 2 8"/>
<Layer name="rock" weightMapId="4" attributes="0.5 0.5 0.5 1 4"/><CombinedLayer name="GRASS" layers="grass01;grass02" noiseFrequency="2"/>
</Layers></TerrainTransformGroup></Scene></i3D>"#;

    fn open_map() -> OpenMap {
        let mut map = scene::MapDocument::from_document(i3dxml::Document::parse(XML).unwrap(), None, scene::PathConfig::default());
        // grass01 überall außer der letzten Spalte (rock), grass02 unbenutzt
        let (w, h) = (8, 8);
        let maps: Vec<Option<terrain::Grid<u8>>> = (0..3)
            .map(|l| Some(terrain::Grid::from_vec(w, h, (0..w * h).map(|i| if (i % w == w - 1) == (l == 2) && l != 1 { 255 } else { 0 }).collect())))
            .collect();
        map.attach_terrain_weights(terrain::weights::pack_weights(&maps).unwrap());
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = Default::default();
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() }
    }

    fn texts(ctx: &egui::Context, st: &mut GroundTexturesState, o: &mut OpenMap, width: f32) -> Vec<String> {
        let mut out = egui::FullOutput::default();
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0))), ..Default::default() };
            out = ctx.run_ui(input, |root| super::ui(root, st, Some(o), &Theme::default()));
        }
        fn collect(s: &egui::Shape, v: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) if !t.galley.text().is_empty() => v.push(t.galley.text().to_string()),
                egui::Shape::Vec(l) => l.iter().for_each(|s| collect(s, v)),
                _ => {}
            }
        }
        let mut v = Vec::new();
        out.shapes.iter().for_each(|s| collect(&s.shape, &mut v));
        v
    }

    #[test]
    fn lists_groups_with_usage_and_shows_details() {
        let ctx = egui::Context::default();
        let mut st = GroundTexturesState::default();
        let mut o = open_map();
        let t = texts(&ctx, &mut st, &mut o, 1000.0);
        let has = |s: &str| t.iter().any(|x| x.contains(s));
        assert!(has("GRASS") && has("rock"), "{t:?}");
        assert!(has("2 Layer · 87,5 %"), "Nutzung der Gruppe: {t:?}");
        assert!(has("1 Layer · 12,5 %"), "{t:?}");
        // Details der ersten Gruppe: Varianten, Einstellungen, LayerAttributes
        for s in ["grass01", "grass02", "Kachelgröße (m)", "Rauschfrequenz", "Oberfläche", "Gras (grass)", "KI-Fahrkosten", "Texturen tauschen…", "Löschen…"] {
            assert!(has(s), "{s} fehlt: {t:?}");
        }
        // Lösch-Vorschlag für rock: Gruppe des Standard-Layers (grass01 → GRASS)
        let l = o.map.terrain_layers().unwrap();
        let groups = l.ground_textures();
        let rock = groups.iter().find(|g| g.name == "rock").unwrap();
        open_delete(&mut st, rock, &groups, &l);
        let d = st.delete.as_ref().unwrap();
        assert_eq!((d.used, d.target.as_deref()), (8, Some("GRASS")));
        let t = texts(&ctx, &mut st, &mut o, 1000.0);
        assert!(t.iter().any(|x| x.contains("Diese Fläche übernimmt")), "{t:?}");
    }

    #[test]
    fn only_unused_filter_and_layer_edits() {
        let ctx = egui::Context::default();
        let mut st = GroundTexturesState::default();
        let mut o = open_map();
        texts(&ctx, &mut st, &mut o, 1000.0);
        // Variante grass02 löschen (wie der Mülleimer in der Tabelle), dann ist nichts mehr unbenutzt
        let l = o.map.terrain_layers().unwrap();
        assert_eq!(o.map.terrain_layer_usage().unwrap(), vec![56, 0, 8]);
        o.map.delete_ground_texture(&[1], &[0]).unwrap();
        st.only_unused = true;
        let t = texts(&ctx, &mut st, &mut o, 1000.0);
        assert!(t.iter().any(|x| x == "Nichts gefunden"), "{t:?}");
        // Einstellung für alle Varianten
        let nodes: Vec<_> = l.layers.iter().filter_map(|x| x.node).take(1).collect();
        set_attr(&mut o.map, &nodes, "unitSize", fmt(3.5), false, "Kachelgröße");
        assert_eq!(o.map.terrain_layers().unwrap().layers[0].unit_size, 3.5);
        let l = o.map.terrain_layers().unwrap();
        set_layer_attribute(&mut o.map, &nodes, &l, 1, 7.0, false, "Oberfläche");
        assert_eq!(o.map.attr(nodes[0], "attributes").as_deref(), Some("0.1 0.2 0.3 7 8"));
    }
}
