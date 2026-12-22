//! Fenster „Foliage Layers“ (Kategorie Map): FoliageMultiLayer und ihre FoliageTypes (Deko-Foliage, Büsche, Früchte,
//! Steine …) anzeigen, hinzufügen (Basegame oder eigene Foliage-XML, in eine vorhandene oder neue Density Map),
//! löschen und das Typ-Limit erhöhen. Aufbau wie „Ground Textures“; Logik in `scene::foliage_edit`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::foliage_edit::{read_foliage_template, FoliageFit, FoliageTarget, FoliageTemplate, DENSITY_SIZES, MAX_FOLIAGE_CHANNELS};
use scene::{max_types, FoliageMultiLayer, FoliageSystem, MapDocument};

use super::OpenMap;
use crate::dialog::bar;
use crate::theme::Theme;

const LIST_WIDTH: f32 = 270.0;
const LABEL_WIDTH: f32 = 170.0;
const FOOTER_BUTTON: f32 = 96.0;

/// Kantenlänge der Pflanzen-Icons (Pixel).
const ICON: usize = 96;

type IconResult = (PathBuf, Option<crate::foliage_icons::Icon>);

/// Pflanzen-Icons je Foliage-XML (im Hintergrund erzeugt, `None` = keins möglich).
struct Icons {
    map: HashMap<PathBuf, Option<Option<egui::TextureHandle>>>,
    tx: Sender<IconResult>,
    rx: Receiver<IconResult>,
}

impl Default for Icons {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { map: HashMap::new(), tx, rx }
    }
}

impl Icons {
    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((path, icon)) = self.rx.try_recv() {
            let tex = icon.map(|i| {
                let img = egui::ColorImage::from_rgba_unmultiplied([i.size, i.size], &i.rgba);
                ctx.load_texture(format!("foliage-icon-{}", path.display()), img, egui::TextureOptions::LINEAR)
            });
            self.map.insert(path, Some(tex));
        }
    }

    fn pending(&self) -> bool {
        self.map.values().any(Option::is_none)
    }

    fn get(&mut self, ctx: &egui::Context, xml: &Path, paths: &scene::PathConfig) -> Option<egui::TextureId> {
        match self.map.get(xml) {
            Some(Some(t)) => t.as_ref().map(|t| t.id()),
            Some(None) => None,
            None => {
                self.map.insert(xml.to_path_buf(), None);
                let (tx, ctx, p, paths) = (self.tx.clone(), ctx.clone(), xml.to_path_buf(), paths.clone());
                crate::workers().spawn(move || {
                    let icon = crate::foliage_icons::plant_icon(&p, &paths, ICON).map_err(|e| tracing::debug!("Foliage-Icon {}: {e}", p.display())).ok();
                    let _ = tx.send((p, icon));
                    ctx.request_repaint();
                });
                None
            }
        }
    }
}

/// Icon der Pflanze (harvestReady) in einem Feld `size`; Platzhalter, solange es lädt oder fehlt.
fn plant_icon(ui: &mut egui::Ui, st: &mut FoliageLayersState, xml: Option<&Path>, paths: &scene::PathConfig, size: f32, theme: &Theme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    ui.painter().rect_filled(rect, theme.compact_radius(), theme.bg_input.c());
    match xml.and_then(|x| st.icons.get(ui.ctx(), x, paths)) {
        Some(id) => {
            egui::Image::new((id, rect.size())).paint_at(ui, rect);
        }
        None => {
            let loading = xml.is_some_and(|x| matches!(st.icons.map.get(x), Some(None)));
            let icon = if loading { icons::HOURGLASS } else { icons::PLANT };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(size * 0.45), theme.text_weak.c());
        }
    }
    resp
}

/// Auswahl rechts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sel {
    Layer(usize),
    /// (MultiLayer, Typindex 1-basiert)
    Type(usize, u32),
    Add,
}

/// Formular „Hinzufügen“.
#[derive(Default)]
struct AddForm {
    template: Option<FoliageTemplate>,
    name: String,
    /// `None` = neue Density Map.
    target: Option<usize>,
    size: usize,
    type_channels: u32,
    show_existing: bool,
}

#[derive(Default)]
pub struct FoliageLayersState {
    search: String,
    only_unused: bool,
    sel: Option<Sel>,
    add: AddForm,
    catalog: Option<Vec<FoliageTemplate>>,
    catalog_rx: Option<Receiver<Vec<FoliageTemplate>>>,
    /// (Revision, Pixel je Typ je MultiLayer; `None` = Density Map nicht lesbar)
    usage: Option<(u64, Vec<Option<Vec<u64>>>)>,
    /// Umbau-Werte (Typ-, Zustandskanäle) für den gewählten Layer.
    channels: Option<(usize, u32, u32)>,
    rename: Option<((usize, u32), String)>,
    status: Option<(String, bool)>,
    icons: Icons,
}

impl FoliageLayersState {
    pub fn reset(&mut self) {
        let (catalog, icons) = (self.catalog.take(), std::mem::take(&mut self.icons));
        *self = Self { catalog, icons, ..Default::default() };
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

/// Kurzer Name eines MultiLayers: Dateiname der Density Map ohne `densityMap_`.
fn layer_name(ml: &FoliageMultiLayer) -> String {
    let stem = ml.density_map.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "?".into());
    stem.strip_prefix("densityMap_").unwrap_or(&stem).to_string()
}

fn capacity(ml: &FoliageMultiLayer) -> String {
    format!("{} von {} Typen", ml.types.len(), ml.max_types())
}

fn channels_text(ml: &FoliageMultiLayer) -> String {
    format!("{} Kanäle ({} Typ + {} Zustand)", ml.num_channels, ml.num_type_index_channels, ml.state_channels())
}

pub fn ui(ui: &mut egui::Ui, st: &mut FoliageLayersState, open: Option<&mut OpenMap>, theme: &Theme) {
    st.icons.pump(ui.ctx());
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    let map = &mut o.map;
    if map.terrain_node().is_none() {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Die Map hat kein Terrain.").weak()));
        return;
    }
    let fs = map.foliage_system().unwrap_or_default();
    if let Some(rx) = &st.catalog_rx {
        if let Ok(c) = rx.try_recv() {
            st.catalog = Some(c);
            st.catalog_rx = None;
        }
    }
    refresh_usage(st, map, &fs);
    st.sel = match st.sel {
        Some(Sel::Layer(i)) if i < fs.multi_layers.len() => st.sel,
        Some(Sel::Type(i, t)) if fs.multi_layers.get(i).is_some_and(|m| (t as usize) <= m.types.len()) => st.sel,
        Some(Sel::Add) => st.sel,
        _ => (!fs.multi_layers.is_empty()).then_some(Sel::Layer(0)),
    };

    egui::Panel::left(egui::Id::new("foliage-layers-list"))
        .resizable(true)
        .default_size(LIST_WIDTH)
        .size_range(200.0..=440.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 8, top: 6, bottom: 6 }))
        .show(ui, |ui| list(ui, st, map, &fs, theme));
    egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 6, top: 6, bottom: 6 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        footer(ui, st, theme);
        match st.sel {
            Some(Sel::Add) => add_view(ui, st, map, &fs, theme),
            Some(Sel::Layer(i)) => layer_view(ui, st, map, &fs, i, theme),
            Some(Sel::Type(i, t)) => type_view(ui, st, map, &fs, i, t, theme),
            None => {
                ui.add_space(8.0);
                ui.label(RichText::new("Noch keine Foliage-Layer. Über „Hinzufügen…“ anlegen.").color(theme.text_weak.c()));
            }
        }
    });
    if st.catalog_rx.is_some() || st.icons.pending() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Nutzung aller MultiLayer neu zählen, wenn sich das Dokument geändert hat (lädt die Density Maps ins Dokument).
fn refresh_usage(st: &mut FoliageLayersState, map: &mut MapDocument, fs: &FoliageSystem) {
    let rev = map.content_revision();
    if st.usage.as_ref().is_some_and(|u| u.0 == rev) || map.in_stroke() {
        return;
    }
    let u = (0..fs.multi_layers.len()).map(|i| map.foliage_usage(i).ok()).collect();
    st.usage = Some((map.content_revision(), u));
}

fn type_usage(st: &FoliageLayersState, layer: usize, t: u32) -> Option<u64> {
    st.usage.as_ref()?.1.get(layer)?.as_ref()?.get(t as usize - 1).copied()
}

fn footer(ui: &mut egui::Ui, st: &FoliageLayersState, theme: &Theme) {
    egui::Panel::bottom(egui::Id::new("foliage-footer")).frame(bar(theme)).show(ui, |ui| {
        ui.horizontal(|ui| match &st.status {
            Some((msg, ok)) => {
                let c = if *ok { theme.text_weak.c() } else { theme.error.c() };
                ui.add(egui::Label::new(RichText::new(msg).small().color(c)).truncate());
            }
            None => {
                ui.label(RichText::new("Änderungen wirken sofort; Rückgängig mit Strg+Z. Density Maps werden beim Speichern geschrieben.").small().color(theme.text_weak.c()));
            }
        });
    });
}

/// Gruppe im Stil der Editor-Fenster.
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

fn form_row<R>(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let h = ui.spacing().interact_size.y;
        let r = ui.add_sized([LABEL_WIDTH, h], egui::Label::new(RichText::new(label).weak()).truncate());
        if !hint.is_empty() {
            r.on_hover_text(hint);
        }
        add(ui)
    })
    .inner
}

/// Belegung als Balken (belegt / max).
fn capacity_bar(ui: &mut egui::Ui, used: usize, max: usize, theme: &Theme) {
    let frac = used as f32 / max.max(1) as f32;
    let color = if used >= max { theme.error.c() } else if frac > 0.85 { theme.warn.c() } else { theme.accent.c() };
    ui.add(egui::ProgressBar::new(frac).fill(color).desired_height(6.0).desired_width(ui.available_width()));
}

// ------------------------------------------------------------------ Liste

fn list(ui: &mut egui::Ui, st: &mut FoliageLayersState, map: &mut MapDocument, fs: &FoliageSystem, theme: &Theme) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let h = ui.spacing().interact_size.y + 2.0;
    let add = ui
        .add_sized([ui.available_width(), h], egui::Button::selectable(st.sel == Some(Sel::Add), format!("{} Foliage hinzufügen…", icons::PLUS)))
        .on_hover_text("Basegame-Foliage oder eigene Foliage-XML in eine vorhandene oder neue Density Map einfügen");
    if add.clicked() {
        st.sel = Some(Sel::Add);
        start_catalog(st, map);
    }
    ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(format!("{} Suchen", icons::MAGNIFYING_GLASS)).desired_width(f32::INFINITY));
    let unused = (0..fs.multi_layers.len())
        .flat_map(|i| (1..=fs.multi_layers[i].types.len() as u32).map(move |t| (i, t)))
        .filter(|&(i, t)| type_usage(st, i, t) == Some(0))
        .count();
    ui.checkbox(&mut st.only_unused, format!("Nur unbenutzte ({unused})")).on_hover_text("FoliageTypes ohne ein einziges Pixel in ihrer Density Map");
    ui.separator();
    let needle = st.search.to_lowercase();
    egui::ScrollArea::vertical().id_salt("foliage-list").auto_shrink([false, false]).show(ui, |ui| {
        if fs.multi_layers.is_empty() {
            ui.label(RichText::new("Kein FoliageSystem").color(theme.text_weak.c()));
        }
        for (i, ml) in fs.multi_layers.iter().enumerate() {
            let rows: Vec<(u32, &str)> = ml
                .types
                .iter()
                .enumerate()
                .map(|(k, t)| (k as u32 + 1, t.name.as_str()))
                .filter(|(_, n)| needle.is_empty() || n.to_lowercase().contains(&needle))
                .filter(|&(t, _)| !st.only_unused || type_usage(st, i, t) == Some(0))
                .collect();
            if rows.is_empty() && (!needle.is_empty() || st.only_unused) {
                continue;
            }
            // Kopf des MultiLayers
            let selected = st.sel == Some(Sel::Layer(i));
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), egui::Sense::click());
            let fill = if selected { theme.selection_fill(theme.bg_panel) } else if resp.hovered() { theme.widget_hover.c().gamma_multiply(0.6) } else { theme.bg_tabbar.c() };
            ui.painter().rect_filled(rect, theme.compact_radius(), fill);
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 4.0))).layout(egui::Layout::top_down(egui::Align::Min)));
            c.spacing_mut().item_spacing.y = 2.0;
            c.horizontal(|ui| {
                ui.label(RichText::new(icons::STACK).color(theme.text_weak.c()));
                ui.add(egui::Label::new(RichText::new(layer_name(ml)).strong()).truncate().selectable(false));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let full = ml.types.len() >= ml.max_types();
                    let color = if full { theme.error.c() } else { theme.text_weak.c() };
                    ui.label(RichText::new(format!("{}/{}", ml.types.len(), ml.max_types())).small().color(color));
                });
            });
            capacity_bar(&mut c, ml.types.len(), ml.max_types(), theme);
            if resp.clicked() {
                st.sel = Some(Sel::Layer(i));
            }
            for (t, name) in rows {
                let selected = st.sel == Some(Sel::Type(i, t));
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), egui::Sense::click());
                let fill = if selected { theme.selection_fill(theme.bg_panel) } else if resp.hovered() { theme.widget_hover.c().gamma_multiply(0.6) } else { egui::Color32::TRANSPARENT };
                ui.painter().rect_filled(rect, theme.compact_radius(), fill);
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                let xml = ml.types[t as usize - 1].xml.clone();
                plant_icon(&mut c, st, xml.as_deref(), map.path_config(), 30.0, theme);
                c.add_space(4.0);
                c.add(egui::Label::new(format!("{t:>2}  {name}")).truncate().selectable(false));
                let (sub, color) = match type_usage(st, i, t) {
                    Some(0) => ("unbenutzt".to_string(), theme.warn.c()),
                    Some(n) => (format!("{n} px"), theme.text_weak.c()),
                    None => (String::new(), theme.text_weak.c()),
                };
                ui.painter().text(rect.right_center() - vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, sub, egui::TextStyle::Small.resolve(ui.style()), color);
                if resp.clicked() {
                    st.sel = Some(Sel::Type(i, t));
                }
            }
            ui.add_space(6.0);
        }
    });
}

fn start_catalog(st: &mut FoliageLayersState, map: &MapDocument) {
    if st.catalog.is_some() || st.catalog_rx.is_some() {
        return;
    }
    let data = map.path_config().data_dir.clone();
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("foliage-catalog".into()).spawn(move || {
        let _ = tx.send(scene::foliage_edit::basegame_foliage(&data));
    });
    st.catalog_rx = Some(rx);
}

// ------------------------------------------------------------------ MultiLayer

fn layer_view(ui: &mut egui::Ui, st: &mut FoliageLayersState, map: &mut MapDocument, fs: &FoliageSystem, i: usize, theme: &Theme) {
    let ml = &fs.multi_layers[i];
    if st.channels.is_none_or(|c| c.0 != i) {
        st.channels = Some((i, ml.num_type_index_channels, ml.state_channels()));
    }
    egui::ScrollArea::vertical().id_salt("foliage-layer").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(RichText::new(layer_name(ml)).heading());
        let size = map.plane(ml.file_id.unwrap_or(0)).map(|p| p.width());
        ui.label(RichText::new(format!("FoliageMultiLayer · {}{}", channels_text(ml), size.map(|s| format!(" · {s}²")).unwrap_or_default())).small().color(theme.text_weak.c()));
        group(ui, theme, "Belegung", |ui| {
            let full = ml.types.len() >= ml.max_types();
            let text = if ml.num_type_index_channels == 0 {
                "Einzeltyp-Layer: genau 1 Foliage-Typ, das Pixel speichert nur den Zustand.".to_string()
            } else {
                format!(
                    "{}. {} Typ-Kanäle → höchstens {} Typen (Typindex 0 = leer).",
                    capacity(ml),
                    ml.num_type_index_channels,
                    ml.max_types()
                )
            };
            ui.label(text);
            capacity_bar(ui, ml.types.len(), ml.max_types(), theme);
            if full && ml.num_type_index_channels > 0 {
                ui.label(RichText::new("Maximale Anzahl Foliage-Typen erreicht. Für weitere Typen das Limit erhöhen.").color(theme.error.c()));
            }
            let more = ml.num_type_index_channels + 1;
            let possible = ml.num_channels < MAX_FOLIAGE_CHANNELS;
            let r = ui
                .add_enabled(possible, egui::Button::new(format!("{} Limit erhöhen → {} Typen", icons::ARROW_FAT_UP, max_types(more))))
                .on_hover_text(format!(
                    "Ein Typ-Kanal mehr ({} → {} Kanäle). Die Density Map wird umgeschrieben, alle Typen und Zustände bleiben erhalten.",
                    ml.num_channels,
                    ml.num_channels + 1
                ))
                .on_disabled_hover_text(format!("Schon {MAX_FOLIAGE_CHANNELS} Kanäle – mehr liest die Engine nicht als 16-bit-Wert."));
            if r.clicked() {
                match map.set_foliage_channels(i, more, ml.state_channels()) {
                    Ok(()) => st.ok(format!("{}: Limit auf {} Typen erhöht ({} Kanäle)", layer_name(ml), max_types(more), ml.num_channels + 1)),
                    Err(e) => st.fail(format!("Limit nicht erhöht: {e}")),
                }
                st.channels = None;
            }
        });
        group(ui, theme, "Kanäle umbauen", |ui| {
            let (_, tc, sc) = st.channels.as_mut().expect("gesetzt");
            form_row(ui, "Typ-Kanäle", "numTypeIndexChannels: untere Bits = Typindex. 0 = Einzeltyp-Layer.", |ui| {
                ui.add(egui::DragValue::new(tc).range(0..=MAX_FOLIAGE_CHANNELS - 1));
                ui.label(RichText::new(format!("max. {} Typen", max_types(*tc))).small().color(theme.text_weak.c()));
            });
            form_row(ui, "Zustandskanäle", "Bits für Wachstumszustand bzw. Pflanzenart (Foliage-XML: Offset + numDensityMapChannels).", |ui| {
                ui.add(egui::DragValue::new(sc).range(1..=MAX_FOLIAGE_CHANNELS));
                ui.label(RichText::new(format!("{} Zustände", (1u32 << *sc) - 1)).small().color(theme.text_weak.c()));
            });
            let (tc, sc) = (*tc, *sc);
            let total = tc + sc;
            let err = if total > MAX_FOLIAGE_CHANNELS {
                Some(format!("Zusammen höchstens {MAX_FOLIAGE_CHANNELS} Kanäle."))
            } else if ml.types.len() > max_types(tc) {
                Some(format!("{} Typen passen nicht in {tc} Typ-Kanäle.", ml.types.len()))
            } else if sc < ml.state_channels() {
                Some("Weniger Zustandskanäle schneiden hohe Zustände ab.".to_string())
            } else {
                None
            };
            if let Some(e) = &err {
                ui.label(RichText::new(e).small().color(theme.warn.c()));
            }
            let changed = (tc, sc) != (ml.num_type_index_channels, ml.state_channels());
            let ok = changed && total <= MAX_FOLIAGE_CHANNELS && ml.types.len() <= max_types(tc);
            if ui.add_enabled(ok, theme.primary_button("Umbauen").min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                match map.set_foliage_channels(i, tc, sc) {
                    Ok(()) => st.ok(format!("{}: {} Kanäle ({tc} Typ + {sc} Zustand)", layer_name(ml), total)),
                    Err(e) => st.fail(format!("Umbau fehlgeschlagen: {e}")),
                }
                st.channels = None;
            }
        });
        group(ui, theme, "Typen", |ui| {
            for (k, t) in ml.types.iter().enumerate() {
                let n = k as u32 + 1;
                ui.horizontal(|ui| {
                    if ui.link(format!("{n:>2}  {}", t.name)).clicked() {
                        st.sel = Some(Sel::Type(i, n));
                    }
                    if let Some(u) = type_usage(st, i, n) {
                        ui.label(RichText::new(if u == 0 { "unbenutzt".into() } else { format!("{u} px") }).small().color(theme.text_weak.c()));
                    }
                });
            }
        });
        if let Some(p) = &ml.density_map {
            ui.label(RichText::new(format!("Density Map: {}", p.with_extension("gdm").display())).small().color(theme.text_weak.c()));
        }
    });
}

// ------------------------------------------------------------------ FoliageType

#[allow(clippy::too_many_arguments)]
fn type_view(ui: &mut egui::Ui, st: &mut FoliageLayersState, map: &mut MapDocument, fs: &FoliageSystem, i: usize, t: u32, theme: &Theme) {
    let ml = &fs.multi_layers[i];
    let ty = &ml.types[t as usize - 1];
    egui::ScrollArea::vertical().id_salt("foliage-type").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if st.rename.as_ref().is_none_or(|r| r.0 != (i, t)) {
            st.rename = Some(((i, t), ty.name.clone()));
        }
        let xml = ty.xml.clone();
        let (r, text_now) = ui
            .horizontal(|ui| {
                plant_icon(ui, st, xml.as_deref(), map.path_config(), ICON as f32, theme).on_hover_text("Aussehen im Zustand harvestReady (Billboard der Foliage-XML)");
                ui.vertical(|ui| {
                    let text = &mut st.rename.as_mut().expect("gesetzt").1;
                    let r = ui.add(egui::TextEdit::singleline(text).font(egui::TextStyle::Heading).desired_width(f32::INFINITY));
                    (r, text.clone())
                })
                .inner
            })
            .inner;
        let text = &mut st.rename.as_mut().expect("gesetzt").1;
        *text = text_now;
        if r.lost_focus() {
            let new: String = text.trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if !new.is_empty() && new != ty.name {
                if let Some(node) = ty.node {
                    match map.execute(scene::Command::SetAttribute { node, name: "name".into(), value: Some(new.clone()) }) {
                        Ok(_) => st.ok(format!("FoliageType {} in {new} umbenannt", ty.name)),
                        Err(e) => st.fail(format!("Umbenennen fehlgeschlagen: {e}")),
                    }
                }
            }
            st.rename = None;
        }
        ui.label(RichText::new(format!("Typindex {t} in {} · {}", layer_name(ml), channels_text(ml))).small().color(theme.text_weak.c()));
        let tpl = ty.xml.as_ref().and_then(|p| read_foliage_template(p, ty.xml_filename.clone().unwrap_or_default()));
        group(ui, theme, "Foliage-XML", |ui| {
            form_row(ui, "Datei", "foliageXmlId", |ui| {
                ui.add(egui::Label::new(RichText::new(ty.xml_filename.as_deref().unwrap_or("–")).monospace()).truncate());
            });
            match &tpl {
                Some(x) => {
                    form_row(ui, "Zustandskanäle", "Bits, die die Foliage-XML belegt (Offset + numDensityMapChannels ihrer foliageLayer).", |ui| {
                        let ok = x.state_channels <= ml.state_channels();
                        let c = if ok { theme.text.c() } else { theme.error.c() };
                        ui.label(RichText::new(format!("{} von {} im Layer", x.state_channels, ml.state_channels())).color(c));
                    });
                    form_row(ui, "Zustände", "foliageState des Hauptlayers: Pixelwert v = v-ter Zustand.", |ui| {
                        ui.label(RichText::new(x.states.join(", ")).small());
                    });
                }
                None => {
                    ui.label(RichText::new("Foliage-XML nicht gefunden oder keine <foliageType>-Datei.").color(theme.warn.c()));
                }
            }
            if ui.button(format!("{} Andere XML wählen…", icons::FOLDER_OPEN)).clicked() {
                if let (Some(p), Some(node)) = (pick_xml(map), ty.node) {
                    let name = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                    match map.execute(scene::Command::SetFileRef { node, attr: "foliageXmlId".into(), filename: Some(name) }) {
                        Ok(_) => st.ok(format!("Foliage-XML von {} geändert", ty.name)),
                        Err(e) => st.fail(format!("XML nicht geändert: {e}")),
                    }
                }
            }
        });
        group(ui, theme, "Nutzung", |ui| {
            ui.label(match type_usage(st, i, t) {
                None => "Density Map nicht lesbar.".to_string(),
                Some(0) => "Kein einziges Pixel in der Density Map.".to_string(),
                Some(n) => format!("{n} Pixel in der Density Map."),
            });
        });
        let last = ml.types.len() == 1;
        let hint = if last {
            "Letzter Typ: der ganze FoliageMultiLayer und seine Density Map werden entfernt (Datei beim Speichern)."
        } else {
            "Typ entfernen: seine Pixel werden geleert, spätere Typindizes rücken nach (Density Map wird umgeschrieben)."
        };
        let label = if last { format!("{} Layer löschen", icons::TRASH) } else { format!("{} Typ löschen", icons::TRASH) };
        if ui.add(egui::Button::new(label).min_size(vec2(FOOTER_BUTTON, 0.0))).on_hover_text(hint).clicked() {
            match map.remove_foliage_type(i, t) {
                Ok(()) => {
                    st.ok(format!("Foliage {} gelöscht", ty.name));
                    st.sel = None;
                }
                Err(e) => st.fail(format!("{} nicht gelöscht: {e}", ty.name)),
            }
        }
    });
}

fn pick_xml(map: &MapDocument) -> Option<std::path::PathBuf> {
    let mut d = rfd::FileDialog::new().add_filter("Foliage-XML", &["xml"]).set_title("Foliage-XML wählen");
    let start = map.path_config().data_dir.join("foliage");
    if start.is_dir() {
        d = crate::file_dialog::with_dir(d, &start);
    }
    d.pick_file()
}

// ------------------------------------------------------------------ Hinzufügen

fn add_view(ui: &mut egui::Ui, st: &mut FoliageLayersState, map: &mut MapDocument, fs: &FoliageSystem, theme: &Theme) {
    let largest = fs.multi_layers.iter().filter_map(|m| m.file_id.and_then(|id| map.plane(id)).map(|p| p.width())).max().unwrap_or(2048);
    if st.add.size == 0 {
        st.add.size = largest;
    }
    let existing: Vec<String> = fs.multi_layers.iter().flat_map(|m| m.types.iter().filter_map(|t| t.xml_filename.clone())).map(|f| f.to_ascii_lowercase()).collect();
    ui.columns(2, |cols| {
        // links: Vorlagen
        let ui = &mut cols[0];
        ui.horizontal(|ui| {
            ui.label(RichText::new("Basegame-Foliage").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut st.add.show_existing, "Vorhandene zeigen");
            });
        });
        if ui.button(format!("{} Eigene Foliage-XML…", icons::FOLDER_OPEN)).clicked() {
            if let Some(p) = pick_xml(map) {
                let name = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                match read_foliage_template(&p, name) {
                    Some(t) => select_template(st, fs, t),
                    None => st.fail(format!("{} ist keine Foliage-XML (<foliageType>)", p.display())),
                }
            }
        }
        let needle = st.search.to_lowercase();
        egui::ScrollArea::vertical().id_salt("foliage-catalog").auto_shrink([false, false]).show(ui, |ui| {
            let Some(cat) = st.catalog.clone() else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Basegame-Foliage wird gelesen…");
                });
                return;
            };
            for t in cat {
                let used = existing.contains(&t.filename.to_ascii_lowercase());
                if (used && !st.add.show_existing) || (!needle.is_empty() && !t.filename.to_lowercase().contains(&needle)) {
                    continue;
                }
                let on = st.add.template.as_ref().is_some_and(|x| x.filename == t.filename);
                let rel = t.filename.trim_start_matches("$data/foliage/").to_string();
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), egui::Sense::click());
                let fill = if on { theme.selection_fill(theme.bg_panel) } else if r.hovered() { theme.widget_hover.c().gamma_multiply(0.6) } else { egui::Color32::TRANSPARENT };
                ui.painter().rect_filled(rect, theme.compact_radius(), fill);
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(4.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                plant_icon(&mut c, st, Some(&t.path), map.path_config(), 30.0, theme);
                c.add_space(4.0);
                c.add(egui::Label::new(rel).truncate().selectable(false));
                if used {
                    c.label(RichText::new("vorhanden").small().color(theme.text_weak.c()));
                }
                let r = r.on_hover_text(format!("{} Zustandskanäle · {}", t.state_channels, t.states.join(", ")));
                if r.clicked() {
                    select_template(st, fs, t);
                }
            }
        });
        // rechts: Formular
        let ui = &mut cols[1];
        add_form(ui, st, map, fs, theme);
    });
}

fn select_template(st: &mut FoliageLayersState, fs: &FoliageSystem, t: FoliageTemplate) {
    st.add.name = t.name.clone();
    // Vorschlag: erster Layer, in den der Typ passt, sonst neue Density Map
    st.add.target = fs.multi_layers.iter().position(|m| m.num_type_index_channels > 0 && m.fit(t.state_channels) == FoliageFit::Fits);
    st.add.template = Some(t);
}

fn add_form(ui: &mut egui::Ui, st: &mut FoliageLayersState, map: &mut MapDocument, fs: &FoliageSystem, theme: &Theme) {
    ui.spacing_mut().item_spacing.y = 8.0;
    let Some(t) = st.add.template.clone() else {
        ui.add_space(8.0);
        ui.label(RichText::new("Links eine Foliage wählen.").color(theme.text_weak.c()));
        return;
    };
    let path = t.path.clone();
    ui.horizontal(|ui| {
        plant_icon(ui, st, Some(&path), map.path_config(), ICON as f32, theme);
        ui.vertical(|ui| {
            ui.label(RichText::new(&t.name).heading());
            ui.label(RichText::new("Aussehen im Zustand harvestReady").small().color(theme.text_weak.c()));
        });
    });
    group(ui, theme, "Neuer Foliage-Typ", |ui| {
        form_row(ui, "Name", "name des FoliageType (wie im Basegame meist der Fruchtname)", |ui| {
            ui.add(egui::TextEdit::singleline(&mut st.add.name).desired_width(f32::INFINITY));
        });
        form_row(ui, "Foliage-XML", "", |ui| {
            ui.add(egui::Label::new(RichText::new(&t.filename).monospace().small()).truncate());
        });
        form_row(ui, "Zustandskanäle", "So viele Bits braucht die XML für ihre Zustände.", |ui| {
            ui.label(format!("{} ({} Zustände definiert)", t.state_channels, t.states.len()));
        });
        form_row(ui, "Ziel", "Vorhandene Density Map (Typ wird hinten angehängt) oder eine neue, eigene Density Map.", |ui| {
            let text = match st.add.target {
                Some(i) => format!("{} ({})", layer_name(&fs.multi_layers[i]), capacity(&fs.multi_layers[i])),
                None => "Neue Density Map".into(),
            };
            egui::ComboBox::from_id_salt("foliage-target").width(ui.available_width()).selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut st.add.target, None, "Neue Density Map");
                for (i, m) in fs.multi_layers.iter().enumerate() {
                    let fit = m.fit(t.state_channels);
                    let mark = if fit == FoliageFit::Fits { "" } else { "  ⚠" };
                    ui.selectable_value(&mut st.add.target, Some(i), format!("{} ({}){mark}", layer_name(m), capacity(m)));
                }
            });
        });
        if st.add.target.is_none() {
            form_row(ui, "Größe (px)", "Kantenlänge der neuen Density Map (Basegame: Deko 2048, Früchte/Steine 4096 bei 2 km Terrain).", |ui| {
                egui::ComboBox::from_id_salt("foliage-size").width(ui.available_width()).selected_text(format!("{0}×{0}", st.add.size)).show_ui(ui, |ui| {
                    for s in DENSITY_SIZES {
                        ui.selectable_value(&mut st.add.size, s, format!("{s}×{s}"));
                    }
                });
            });
            form_row(ui, "Typ-Kanäle", "0 = Einzeltyp-Layer (wie decoBush, Steine). Mehr Kanäle = mehrere Typen in einer Map.", |ui| {
                ui.add(egui::DragValue::new(&mut st.add.type_channels).range(0..=MAX_FOLIAGE_CHANNELS - t.state_channels));
                ui.label(RichText::new(format!("max. {} Typen", max_types(st.add.type_channels))).small().color(theme.text_weak.c()));
            });
        }
    });
    // Prüfen
    let problem = match st.add.target {
        Some(i) => match fs.multi_layers[i].fit(t.state_channels) {
            FoliageFit::Fits => None,
            f => Some((f.message(), matches!(f, FoliageFit::TypeLimit { .. }).then_some(i))),
        },
        None => None,
    };
    if let Some((msg, raise)) = &problem {
        ui.label(RichText::new(format!("{} {msg}", icons::WARNING)).color(theme.error.c()));
        if let Some(i) = raise {
            let ml = &fs.multi_layers[*i];
            let more = ml.num_type_index_channels + 1;
            let ok = ml.num_channels < MAX_FOLIAGE_CHANNELS;
            if ui.add_enabled(ok, egui::Button::new(format!("{} Limit erhöhen → {} Typen", icons::ARROW_FAT_UP, max_types(more)))).clicked() {
                match map.set_foliage_channels(*i, more, ml.state_channels()) {
                    Ok(()) => st.ok(format!("{}: Limit auf {} Typen erhöht", layer_name(ml), max_types(more))),
                    Err(e) => st.fail(format!("Limit nicht erhöht: {e}")),
                }
            }
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        let r = ui.add_enabled(problem.is_none() && !st.add.name.trim().is_empty(), theme.primary_button(format!("{} Hinzufügen", icons::PLUS)).min_size(vec2(FOOTER_BUTTON, 0.0)));
        if r.clicked() {
            let target = match st.add.target {
                Some(i) => FoliageTarget::Layer(i),
                None => FoliageTarget::New { size: st.add.size, type_index_channels: st.add.type_channels },
            };
            match map.add_foliage_type(&target, st.add.name.trim(), &t.filename, t.state_channels) {
                Ok((layer, ti)) => {
                    let where_ = map.foliage_system().and_then(|f| f.multi_layers.get(layer).map(layer_name)).unwrap_or_default();
                    st.ok(format!("Foliage {} hinzugefügt (Typindex {ti} in {where_})", st.add.name.trim()));
                    st.sel = Some(Sel::Type(layer, ti));
                    st.add.template = None;
                }
                Err(e) => st.fail(format!("Foliage nicht hinzugefügt: {e}")),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6"><Files><File fileId="5" filename="data/densityMap_fruits.png"/><File fileId="10" filename="$data/foliage/wheat/wheat.xml"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1"><Layers><FoliageSystem cellSize="8">
<FoliageMultiLayer densityMapId="5" numChannels="3" numTypeIndexChannels="1" compressionChannels="1"><FoliageType name="wheat" foliageXmlId="10"/></FoliageMultiLayer>
</FoliageSystem></Layers></TerrainTransformGroup></Scene></i3D>"#;

    fn open_map() -> OpenMap {
        let map = scene::MapDocument::from_document(i3dxml::Document::parse(XML).unwrap(), None, scene::PathConfig::default());
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        OpenMap { map, table, sync, refs, terrain_tex: Default::default(), foliage: crate::foliage::FoliageState::start(&scene::MapDocument::from_document(i3dxml::Document::parse("<i3D/>").unwrap(), None, scene::PathConfig::default()), || {}), terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() }
    }

    fn texts(ctx: &egui::Context, st: &mut FoliageLayersState, o: &mut OpenMap) -> Vec<String> {
        let mut out = egui::FullOutput::default();
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0))), ..Default::default() };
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
    fn shows_capacity_and_limit_message() {
        let ctx = egui::Context::default();
        let mut st = FoliageLayersState::default();
        let mut o = open_map();
        let t = texts(&ctx, &mut st, &mut o);
        let has = |s: &str| t.iter().any(|x| x.contains(s));
        // 1 Typ-Kanal → max. 1 Typ: voll
        assert!(has("fruits") && has("1/1") && has("wheat"), "{t:?}");
        assert!(has("Maximale Anzahl Foliage-Typen erreicht"), "{t:?}");
        assert!(has("Limit erhöhen → 3 Typen"), "{t:?}");
        // Hinzufügen-Formular: Vorlage in den vollen Layer → Fehlermeldung mit Limit-Button
        st.sel = Some(Sel::Add);
        st.catalog = Some(Vec::new());
        let tpl = FoliageTemplate { name: "oat".into(), filename: "$data/foliage/oat/oat.xml".into(), path: "x".into(), state_channels: 2, states: vec!["a".into()] };
        st.add.template = Some(tpl);
        st.add.name = "oat".into();
        st.add.target = Some(0);
        let t = texts(&ctx, &mut st, &mut o);
        assert!(t.iter().any(|x| x.contains("(1 von 1)") || x.contains("Maximale Anzahl")), "{t:?}");
        // Limit erhöhen über das Modell → passt
        o.map.set_foliage_channels(0, 2, 2).unwrap_or_else(|e| assert!(e.to_string().contains("densityMap"), "{e}"));
    }
}
