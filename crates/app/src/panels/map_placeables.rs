//! Fenster „Placeables der Map“ (Kategorie Gebäude): Gebäude mit Eintrag in der `placeables.xml` setzen und duplizieren,
//! alle Einträge prüfen, Baugrenze bearbeiten. Die Logik liegt in `scene::map_placeables`.

use std::path::PathBuf;

use eframe::egui::{self, vec2, Align, Align2, Color32, FontId, Layout, Pos2, RichText, Stroke};
use egui_phosphor::regular as icons;
use render::glam::{Vec2, Vec3};
use scene::asset_catalog::{self, Asset, ObjectKind};
use scene::fields::paint::Severity;
use scene::map_placeables::{Issue, MapFile, PlacedNode, Repair};

use super::widgets::{self, form_row, group, Background, Message, FOOTER_BUTTON};
use super::{OpenMap, PanelRequest};
use crate::dialog::bar;
use crate::gizmo::View;
use crate::theme::Theme;

const ROW: f32 = 22.0;
/// Beschriftungsspalte des Fensters.
const LABEL: f32 = 96.0;
const RED: Color32 = Color32::from_rgb(235, 70, 60);

#[derive(Default)]
pub struct MapPlaceablesState {
    search: String,
    catalog: Background<Vec<Asset>>,
    /// Gewählte Gebäude-XML.
    xml: Option<PathBuf>,
    yaw: f32,
    import: bool,
    only_issues: bool,
    /// Stand der Map, Befunde und Gebäude dazu.
    list: Option<(u64, Vec<Issue>, Vec<PlacedNode>)>,
    status: Message,
}

impl MapPlaceablesState {
    /// Katalog und Befunde in der neuen Sprache einlesen.
    pub fn language_changed(&mut self) {
        self.catalog = Default::default();
        self.list = None;
    }

    /// Andere Map geöffnet.
    pub fn reset(&mut self) {
        *self = Self { catalog: std::mem::take(&mut self.catalog), ..Default::default() };
    }
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn ui(ui: &mut egui::Ui, st: &mut MapPlaceablesState, open: Option<&mut OpenMap>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new(t!("No I3D loaded")).weak()));
        return;
    };
    o.map.load_map_files();
    if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
        o.map.refresh_xml_files();
    }
    // Beim Ziehen im Viewport ändert sich die Map in jedem Bild
    let rev = o.map.content_revision();
    let busy = o.map.in_transaction() || ui.input(|i| i.pointer.any_down());
    if st.list.as_ref().is_none_or(|(r, ..)| *r != rev && !busy) {
        let issues = o.map.check_placeables();
        st.list = Some((rev, issues, o.map.placed_nodes()));
    }
    let paths = o.map.path_config().clone();
    st.catalog.start("placeable-catalog", move || {
        let all = asset_catalog::basegame(&paths);
        all.iter().filter(|a| a.kind == Some(ObjectKind::Building)).cloned().collect()
    });
    st.catalog.poll(ui.ctx());

    egui::Panel::bottom("map_placeables_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, o, theme));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(8).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            header(ui, st, o);
            super::mod_data::conflicts(ui, &mut o.map, &mut st.status, theme);
            group(ui, theme, t!("Place building"), |ui| choose(ui, st, o, theme));
            let title = t!("Buildings of the map ({})", st.list.as_ref().map_or(0, |l| l.2.len()));
            group(ui, theme, &title, |ui| buildings(ui, st, o, theme, requests));
            group(ui, theme, t!("Build boundary"), |ui| boundary(ui, st, o));
            if st.status.0.is_some() {
                st.status.show(ui, theme);
            } else {
                ui.label(RichText::new(t!("placeables.xml, modDesc.xml and map XML are saved with the map")).small().weak());
            }
        });
    });
}

/// Quellenzeile: geladene `placeables.xml`.
fn header(ui: &mut egui::Ui, st: &mut MapPlaceablesState, o: &mut OpenMap) {
    ui.horizontal(|ui| {
        let file = o.map.map_file(MapFile::Placeables).map(|f| (f.path.clone(), o.map.is_read_only(f)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(icons::FOLDER_OPEN).on_hover_text(t!("Load another placeables.xml")).clicked() {
                let mut d = crate::file_dialog::FileDialog::new().add_filter("XML", &["xml"]).set_title(t!("Choose placeables.xml"));
                if let Some(dir) = o.map.path().and_then(|p| p.parent()) {
                    d = crate::file_dialog::with_dir(d, dir);
                }
                if let Some(p) = d.pick_file() {
                    let r = o.map.open_map_file(MapFile::Placeables, &p);
                    st.status.report("placeables.xml", r, |_| t!("{} loaded", p.display()));
                }
            }
            let read_only = file.as_ref().is_some_and(|f| f.1);
            if (file.is_none() || read_only) && ui.button(if read_only { t!("Copy into the mod") } else { t!("Create##file") }).on_hover_text(t!("Creates the file next to the map XML and adds it to the modDesc.xml")).clicked() {
                let r = o.map.create_placeables_file();
                st.status.report("placeables.xml", r, |p| t!("{} created", p.display()));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| match &file {
                Some((p, read_only)) => {
                    let text = format!("{} {}{}", icons::FILE_CODE, file_name(p), if *read_only { t!(" (game folder, read-only)") } else { "" });
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(p.display().to_string());
                }
                None => {
                    ui.label(RichText::new(t!("No placeables.xml found")).weak());
                }
            });
        });
    });
}

fn choose(ui: &mut egui::Ui, st: &mut MapPlaceablesState, o: &mut OpenMap, theme: &Theme) {
    form_row(ui, LABEL, t!("Search"), t!("Buildings of the game. Own buildings from the mod via the folder button"), |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(icons::FOLDER_OPEN).on_hover_text(t!("Choose building XML from the mod")).clicked() {
                let mut d = crate::file_dialog::FileDialog::new().add_filter("XML", &["xml"]).set_title(t!("Choose building XML"));
                if let Some(dir) = o.map.path().and_then(asset_catalog::project_dir) {
                    d = crate::file_dialog::with_dir(d, &dir);
                }
                if let Some(p) = d.pick_file() {
                    st.xml = Some(p);
                }
            }
            ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(t!("Name, category or file")).desired_width(f32::INFINITY));
        });
    });
    match st.catalog.get() {
        None => {
            ui.label(RichText::new(t!("Reading buildings …")).weak());
        }
        Some(all) => {
            let hits: Vec<&Asset> = all.iter().filter(|a| a.matches(&st.search)).collect();
            egui::ScrollArea::vertical().id_salt("map_placeables_catalog").max_height(5.0 * ROW).min_scrolled_height(5.0 * ROW).auto_shrink([false, false]).show_rows(ui, ROW, hits.len(), |ui, rows| {
                for a in &hits[rows] {
                    let xml = a.xml.clone().unwrap_or_default();
                    if text_row(ui, None, &a.name, &file_name(&xml), st.xml.as_ref() == Some(&xml), theme).on_hover_text(xml.display().to_string()).clicked() {
                        st.xml = Some(xml);
                    }
                }
            });
        }
    }
    form_row(ui, LABEL, t!("Building XML"), "", |ui| match &st.xml {
        Some(p) => ui.add(egui::Label::new(file_name(p)).truncate()).on_hover_text(p.display().to_string()),
        None => ui.label(RichText::new(t!("none chosen yet")).weak()),
    });
    form_row(ui, LABEL, t!("Rotation (°)"), t!("Rotation around the vertical axis"), |ui| {
        let w = ui.available_width();
        ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(&mut st.yaw).speed(1.0).range(-360.0..=360.0));
    });
    ui.checkbox(&mut st.import, t!("Import as own objects"))
        .on_hover_text(t!("Otherwise the building stays a reference: smaller map file, and changes to the original show up in the map"));
}

/// Listenzeile mit optionalem Symbol und einem Zusatz rechts.
fn text_row(ui: &mut egui::Ui, icon: Option<(&str, Color32)>, text: &str, extra: &str, selected: bool, theme: &Theme) -> egui::Response {
    let (rect, resp) = widgets::list_row(ui, ROW, selected, Color32::TRANSPARENT, theme);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
    if let Some((icon, color)) = icon {
        row.add(egui::Label::new(RichText::new(icon).color(color)).selectable(false));
    }
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add(egui::Label::new(RichText::new(extra).small().weak()).selectable(false));
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(text).truncate().selectable(false)));
    });
    resp
}

fn buildings(ui: &mut egui::Ui, st: &mut MapPlaceablesState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let Some((_, issues, placed)) = &st.list else { return };
    let with_issue: std::collections::HashSet<_> = issues.iter().filter_map(|i| i.node).collect();
    let rest: Vec<&PlacedNode> = placed.iter().filter(|p| !st.only_issues && !with_issue.contains(&p.node)).collect();
    let mut clicked = None;
    let total = issues.len() + rest.len();
    if total == 0 {
        ui.label(RichText::new(if placed.is_empty() { t!("No buildings placed yet.") } else { t!("Everything is fine.") }).weak());
    } else {
        egui::ScrollArea::vertical().id_salt("map_placeables_list").max_height(6.0 * ROW).min_scrolled_height(6.0 * ROW).auto_shrink([false, true]).show_rows(ui, ROW, total, |ui, rows| {
            for i in rows {
                let (resp, node) = match issues.get(i) {
                    Some(issue) => {
                        let icon = match issue.severity {
                            Severity::Error => (icons::X_CIRCLE, theme.error.c()),
                            Severity::Warning => (icons::WARNING, theme.warn.c()),
                            Severity::Info => (icons::INFO, theme.text_weak.c()),
                        };
                        let selected = issue.node.is_some_and(|n| o.map.selection.contains(n));
                        (text_row(ui, Some(icon), &issue.text, "", selected, theme).on_hover_text(&issue.text), issue.node)
                    }
                    None => {
                        let p = rest[i - issues.len()];
                        let xml = p.xml_filename.as_deref().unwrap_or_default();
                        let icon = (icons::CHECK_CIRCLE, theme.text_weak.c());
                        let short = xml.rsplit('/').next().unwrap_or_default();
                        (text_row(ui, Some(icon), &p.name, short, o.map.selection.contains(p.node), theme).on_hover_text(xml), Some(p.node))
                    }
                };
                if resp.clicked() {
                    clicked = node;
                }
            }
        });
    }
    let count = |r: Repair| issues.iter().filter(|i| i.repair == Some(r)).count();
    let (complete, orphans, register) = (count(Repair::Complete), count(Repair::RemoveEntry), count(Repair::Register));
    let has_file = o.map.map_file(MapFile::Placeables).is_some();
    let complete = complete + usize::from(!has_file) * placed.len();
    ui.checkbox(&mut st.only_issues, t!("Show findings only"));
    ui.columns(3, |cols| {
        let mut button = |i: usize, text: &str, on: bool, hint: &str| {
            let size = vec2(cols[i].available_width(), cols[i].spacing().interact_size.y);
            cols[i].add_enabled_ui(on, |ui| ui.add_sized(size, egui::Button::new(text))).inner.on_hover_text(hint).on_disabled_hover_text(hint).clicked()
        };
        if button(0, t!("Complete"), complete > 0, t!("Reassign missing and duplicate uniqueIds and create missing entries in the placeables.xml")) {
            let r = o.map.complete_placeables();
            st.status.report(t!("Complete"), r, |c| t!("{} uniqueId, {} entries", c.ids, c.entries));
        }
        if button(1, t!("Clean up"), orphans > 0, t!("Delete entries whose building no longer exists in the map")) {
            let r = o.map.remove_orphaned_entries();
            st.status.report(t!("Orphaned entries"), r, |n| t!("{n} entry/entries deleted"));
        }
        if button(2, t!("Add to modDesc"), register > 0, t!("Without defaultPlaceablesXMLFilename in the modDesc.xml the game does not load the file")) {
            let r = o.map.register_placeables();
            st.status.report("modDesc.xml", r, |_| t!("placeables.xml added").into());
        }
    });
    if let Some(n) = clicked.filter(|&n| o.map.is_node(n)) {
        o.map.selection.set([n]);
        requests.push(PanelRequest::FocusSelection);
    }
}

fn boundary(ui: &mut egui::Ui, st: &mut MapPlaceablesState, o: &mut OpenMap) {
    let Some(points) = o.map.map_file(MapFile::Map).map(|_| o.map.boundary()) else {
        ui.label(RichText::new(t!("No map XML found whose <filename> points to this i3d.")).weak());
        return;
    };
    let mut change: Option<Vec<Vec2>> = None;
    match &points {
        None => {
            ui.label(RichText::new(t!("None given, the default of the game applies.")).weak());
        }
        Some(points) => {
            let mut edited = points.clone();
            let mut remove = None;
            egui::ScrollArea::vertical().id_salt("map_placeables_boundary").max_height(4.0 * 28.0).min_scrolled_height(4.0 * 28.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, p) in edited.iter_mut().enumerate() {
                    form_row(ui, LABEL, &t!("Point {}", i + 1), "", |ui| {
                        let w = (ui.available_width() - 32.0 - 2.0 * ui.spacing().item_spacing.x) / 2.0;
                        for (v, prefix) in [(&mut p.x, "X "), (&mut p.y, "Z ")] {
                            let r = ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(v).speed(0.5).max_decimals(3).prefix(prefix).suffix(" m"));
                            // Ein ganzes Ziehen ist ein Undo-Schritt
                            if r.drag_started() {
                                o.map.begin_transaction(t!("Build boundary"));
                            }
                            if r.changed() {
                                change = Some(Vec::new());
                            }
                            if r.drag_stopped() {
                                change.get_or_insert_default();
                                ui.data_mut(|d| d.insert_temp(egui::Id::new("boundary_commit"), true));
                            }
                        }
                        if ui.add_enabled(points.len() > 3, egui::Button::new(icons::TRASH).min_size(vec2(24.0, 0.0))).on_hover_text(t!("Delete point")).clicked() {
                            remove = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = remove {
                edited.remove(i);
                change = Some(Vec::new());
            }
            if change.is_some() {
                change = Some(edited);
            }
        }
    }
    let spline = o.map.selection.primary().and_then(|n| Some((o.map.world_matrix(n)?, o.map.spline(n)?)));
    let spline: Option<Vec<Vec2>> = spline.map(|(m, s)| s.points.iter().map(|&p| m.transform_point3(Vec3::from(p))).map(|p| Vec2::new(p.x, p.z)).collect());
    ui.columns(3, |cols| {
        let mut button = |i: usize, text: &str, on: bool, hint: &str| {
            let size = vec2(cols[i].available_width(), cols[i].spacing().interact_size.y);
            cols[i].add_enabled_ui(on, |ui| ui.add_sized(size, egui::Button::new(text))).inner.on_hover_text(hint).on_disabled_hover_text(hint).clicked()
        };
        if button(0, t!("Create square"), o.map.default_boundary().is_some(), t!("Square with 40 m distance to the edge of the terrain")) {
            change = o.map.default_boundary();
        }
        if button(1, t!("From spline"), spline.as_ref().is_some_and(|s| s.len() > 2), t!("Takes the points of the selected spline. This way any shape can be drawn in the viewport")) {
            change = spline.map(|mut s| {
                if s.first() == s.last() {
                    s.pop();
                }
                s
            });
        }
        if button(2, t!("Remove"), points.is_some(), t!("After that the default of the game applies again")) {
            change = Some(Vec::new());
        }
    });
    if let Some(points) = change {
        if let Err(e) = o.map.set_boundary(&points) {
            st.status.fail(t!("Build boundary: {e}"));
        }
    }
    if ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("boundary_commit"))).is_some() {
        o.map.commit_transaction();
    }
}

fn footer(ui: &mut egui::Ui, st: &mut MapPlaceablesState, o: &mut OpenMap, theme: &Theme) {
    let size = vec2(FOOTER_BUTTON, 0.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let place = ui
            .add_enabled(st.xml.is_some(), theme.primary_button(t!("Place")).min_size(size))
            .on_hover_text(t!("Places the building at the point the camera looks at, including uniqueId and entry"))
            .on_disabled_hover_text(t!("Choose a building first"));
        if let Some(xml) = st.xml.clone().filter(|_| place.clicked()) {
            let at = o.last_view_ray.zip(o.terrain.as_deref()).and_then(|(ray, t)| crate::field_overlay::ray_terrain(t, &ray)).unwrap_or_default();
            let r = o.map.place_placeable(&xml, at, st.yaw, !st.import);
            st.status.report(t!("Place building"), r, |n| format!("„{}“", o.map.name(n)));
        }
        let chosen = o.map.selection.primary().filter(|n| st.list.as_ref().is_some_and(|l| l.2.iter().any(|p| p.node == *n)));
        let duplicate = ui
            .add_enabled(chosen.is_some(), egui::Button::new(t!("Duplicate")).min_size(size))
            .on_hover_text(t!("Copy at the same spot, with its own uniqueId and the settings of the entry. Then move it"))
            .on_disabled_hover_text(t!("First select a building from the list"));
        if let Some(n) = chosen.filter(|_| duplicate.clicked()) {
            let r = o.map.duplicate_placeable(n);
            st.status.report(t!("Duplicate building"), r, |n| format!("„{}“", o.map.name(n)));
        }
    });
}

/// Baugrenze als geschlossene Linie auf dem Gelände, solange das Fenster offen ist.
pub fn paint_boundary(painter: &egui::Painter, o: &OpenMap, view: &View) {
    let Some(points) = o.map.boundary().filter(|p| p.len() > 1) else { return };
    let height = |p: Vec2| o.terrain.as_deref().and_then(|t| t.height_at_world(p.x, p.y)).unwrap_or(0.0) + 0.5;
    let project = |p: Vec2| view.project(Vec3::new(p.x, height(p), p.y)).map(|v| Pos2::new(v.x, v.y));
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let steps = ((b - a).length() / 10.0).ceil().clamp(1.0, 500.0) as usize;
        let line: Vec<Option<Pos2>> = (0..=steps).map(|k| project(a.lerp(b, k as f32 / steps as f32))).collect();
        for pair in line.windows(2) {
            if let [Some(p), Some(q)] = pair {
                painter.line_segment([*p, *q], Stroke::new(2.5, RED));
            }
        }
        if let Some(p) = line[0] {
            painter.circle_filled(p, 4.0, RED);
            painter.text(p + vec2(7.0, -7.0), Align2::LEFT_BOTTOM, (i + 1).to_string(), FontId::proportional(12.0), RED);
        }
    }
}
