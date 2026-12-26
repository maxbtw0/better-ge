//! Field Toolkit (eigenes Fenster): Nachbau des GE-MapToolkit-Plugins „Field“ (`MapToolkitField.lua`) plus
//! Zeichenmodus, Startfrucht (`fields.xml`) und „Clear Foliage“ über **alle** FoliageMultiLayer.
//! Plan/Verhalten: `docs/plans/field-toolkit.md`. Die Logik liegt in `scene::fields`, hier nur UI.

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use render::glam::Vec3;
use scene::fields::config::{find_fields_config, fruit_choices, FieldStart, FieldsConfig, FruitChoice, GROUND_TYPES};
use scene::fields::paint::{FieldIssue, IssueKind, PaintReport, Severity, FARMLAND_LAYER, GROUND_LAYER};
use scene::fields::SIMPLIFY_THRESHOLD;
use scene::{NodeId, SceneError};

use super::widgets::{self, Message};
use super::{OpenMap, PanelRequest};
use crate::field_overlay::FieldViewState;
use crate::keybinds::{Command, Gesture, Keybinds};
use crate::theme::Theme;

/// UI-Zustand des Fensters.
pub struct FieldToolkitState {
    /// Aktionen auf alle Felder statt nur auf die ausgewählten.
    pub all_fields: bool,
    /// GroundType-Wert für „Felder neu malen“ (GE: 2 = Cultivated).
    pub ground_value: u32,
    /// GroundAngle beim Malen (`None` = Richtung im Feld unverändert lassen).
    pub ground_angle: Option<u32>,
    pub simplify_threshold: f32,
    pub sort_highest_z_first: bool,
    pub issues: Vec<FieldIssue>,
    /// Revision der Map bei der letzten Validierung.
    pub issues_revision: Option<u64>,
    pub message: Message,
    list: Option<((u64, u64), Vec<Row>)>,
}

impl Default for FieldToolkitState {
    fn default() -> Self {
        Self {
            all_fields: false,
            ground_value: 2,
            ground_angle: None,
            simplify_threshold: SIMPLIFY_THRESHOLD,
            sort_highest_z_first: false,
            issues: Vec::new(),
            issues_revision: None,
            message: Message::default(),
            list: None,
        }
    }
}

impl FieldToolkitState {
    pub fn invalidate_list(&mut self) {
        self.list = None;
    }

    /// Neue Map geöffnet.
    pub fn reset(&mut self) {
        *self = Self { ground_value: self.ground_value, ground_angle: self.ground_angle, simplify_threshold: self.simplify_threshold, ..Default::default() };
    }
}

/// `fields.xml` der offenen Map (Teil von [`OpenMap`]).
#[derive(Default)]
pub struct FieldConfigState {
    pub searched: bool,
    pub map_xml: Option<PathBuf>,
    pub config: Option<FieldsConfig>,
    pub fruits: Option<Vec<FruitChoice>>,
    pub error: Option<String>,
}

impl FieldConfigState {
    pub fn is_dirty(&self) -> bool {
        self.config.as_ref().is_some_and(|c| c.dirty)
    }

    fn ensure(&mut self, map: &scene::MapDocument) {
        if self.searched {
            return;
        }
        self.searched = true;
        if let Some((xml, path)) = find_fields_config(map) {
            self.map_xml = Some(xml);
            if path.exists() {
                match FieldsConfig::load(&path) {
                    Ok(c) => self.config = Some(c),
                    Err(e) => self.error = Some(e.to_string()),
                }
            } else {
                self.config = Some(FieldsConfig::new_empty(&path));
            }
        }
    }

    /// Schreibt die fields.xml, falls geändert.
    pub fn save(&mut self, paths: &scene::PathConfig) -> Result<Option<PathBuf>, SceneError> {
        match &mut self.config {
            Some(c) if c.dirty => c.save(paths).map(|_| Some(c.path.clone())),
            _ => Ok(None),
        }
    }
}

struct Row {
    node: NodeId,
    index: usize,
    name: String,
    ha: f32,
    points: usize,
    farmland: Option<u32>,
}

fn rows(o: &mut OpenMap) -> Vec<Row> {
    let set = o.map.field_set();
    let farm = o.map.plane_def_by_name(FARMLAND_LAYER).filter(|d| o.map.load_plane(d.file_id).is_ok());
    let frame = o.map.terrain_frame();
    let img = farm.as_ref().and_then(|d| o.map.plane(d.file_id));
    set.fields
        .iter()
        .map(|f| Row {
            node: f.node,
            index: f.index,
            name: f.name.clone(),
            ha: f.area_ha(),
            points: f.points.len(),
            farmland: match (img, frame, f.label()) {
                (Some(img), Some(frame), Some(l)) => scene::fields::paint::sample(img, frame, l.x, l.y),
                _ => None,
            },
        })
        .collect()
}

/// Ergebnis einer Aktion melden (Konsole + Fensterzeile).
fn reports_text(r: &[PaintReport]) -> String {
    r.iter().map(|p| format!("{} {} px", p.plane, p.pixels)).collect::<Vec<_>>().join(", ")
}

/// Breite der Beschriftungsspalte in den Abschnitten.
const LABEL_WIDTH: f32 = 120.0;

fn section(ui: &mut egui::Ui, id: &str, title: String, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    widgets::section(ui, ("field_toolkit", id), title, open, add);
}

fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    widgets::grid_row(ui, LABEL_WIDTH, label, hint, add);
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    widgets::grid(ui, ("field_toolkit_grid", id), add);
}

pub fn ui(
    ui: &mut egui::Ui,
    st: &mut FieldToolkitState,
    view: &mut FieldViewState,
    open: Option<&mut OpenMap>,
    theme: &Theme,
    requests: &mut Vec<PanelRequest>,
    keys: &Keybinds,
) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new(t!("No I3D loaded")).weak()));
        return;
    };
    let rev = crate::field_overlay::fields_revision(&o.map);
    if st.list.as_ref().is_none_or(|(r, _)| *r != rev) {
        st.list = Some((rev, rows(o)));
    }
    o.fields_config.ensure(&o.map);
    if let Some(n) = view.created.take() {
        st.message.0 = Some((true, t!("Field “{}” drawn", o.map.name(n))));
    }
    header(ui, st, o, theme);
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        section(ui, "list", t!("{} Fields", icons::LIST_BULLETS), true, |ui| list_section(ui, st, o, theme, requests, keys));
        section(ui, "create", t!("{} New field", icons::PLUS_CIRCLE), true, |ui| create_section(ui, st, view, o, keys));
        section(ui, "convert", t!("{} Convert old fields (FS19/FS22)", icons::ARROWS_CLOCKWISE), false, |ui| super::field_convert::ui(ui, &mut view.convert, &mut st.message, o));
        let tg = targets(st, o);
        section(ui, "shape", t!("{} Shape & points", icons::POLYGON), true, |ui| shape_section(ui, st, o, &tg));
        section(ui, "names", t!("{} Names & order", icons::SORT_ASCENDING), false, |ui| names_section(ui, st, o, &tg));
        section(ui, "paint", t!("{} Paint map", icons::PAINT_BRUSH), true, |ui| paint_section(ui, st, view, o, &tg, keys));
        section(ui, "start", t!("{} Start fruit & missions", icons::PLANT), false, |ui| start_section(ui, st, o, keys));
        section(ui, "validate", t!("{} Check", icons::CHECK_CIRCLE), false, |ui| validate_section(ui, st, o, theme, requests));
        section(ui, "display", t!("{} Display in the viewport", icons::EYE), false, |ui| display_section(ui, view, o));
    });
}

/// Fester Kopf: Übersicht + letzte Meldung.
fn header(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, theme: &Theme) {
    let (n, ha) = st.list.as_ref().map_or((0, 0.0), |(_, r)| (r.len(), r.iter().map(|x| x.ha).sum::<f32>()));
    ui.horizontal(|ui| match o.map.fields_root() {
        Some(r) => {
            ui.label(RichText::new(t!("{n} fields · {ha:.2} ha")).strong());
            ui.label(RichText::new(t!("under “{}”", o.map.name(r))).weak());
        }
        None => {
            ui.label(RichText::new(t!("{} No field root in this map", icons::WARNING)).color(theme.warn.c()));
            if ui.button(t!("Create field root")).on_hover_text(t!("Node “fields” under “gameplay” with onCreate = FieldUtil.onCreate")).clicked() {
                let r = o.map.create_fields_root();
                st.message.report(t!("Field root"), r, |n| t!("“{}” created", o.map.name(n)));
            }
        }
    });
    st.message.show(ui, theme);
}

fn list_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>, keys: &Keybinds) {
    let Some((_, list)) = &st.list else { return };
    if list.is_empty() {
        ui.label(RichText::new(t!("No fields yet – draw one under “New field”.")).weak());
        return;
    }
    let selected = o.map.fields_of(o.map.selection.nodes());
    let cfg = o.fields_config.config.as_ref();
    let issue_of = |n: NodeId| st.issues.iter().filter(|i| i.field == n).map(|i| i.severity).max();
    let mut clicked: Option<(NodeId, bool, bool)> = None;
    egui::Frame::group(ui.style()).inner_margin(4.0).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("field_list").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("field_grid").striped(true).num_columns(6).spacing([14.0, 3.0]).show(ui, |ui| {
                for h in [t!("Field"), t!("Area"), t!("Points"), t!("Farmland"), t!("Start fruit"), ""] {
                    ui.label(RichText::new(h).weak().small());
                }
                ui.end_row();
                for r in list {
                    let sel = selected.contains(&r.node);
                    let modifier = keys.modifier(Gesture::ToggleSelection).label();
                    let resp = ui.selectable_label(sel, &r.name).on_hover_text(t!("Click: select · {modifier}+click: add · double-click: fly to"));
                    if resp.clicked() {
                        clicked = Some((r.node, ui.input(|i| keys.held(Gesture::ToggleSelection, i.modifiers)), false));
                    }
                    if resp.double_clicked() {
                        clicked = Some((r.node, false, true));
                    }
                    ui.label(format!("{:.2} ha", r.ha));
                    ui.label(r.points.to_string());
                    ui.label(r.farmland.map_or("–".into(), |f| f.to_string()));
                    let start = cfg.and_then(|c| c.get(r.index as u32 + 1));
                    ui.label(start.map_or_else(|| RichText::new(t!("none##fruit")).weak(), |s| RichText::new(s.fruit)));
                    match issue_of(r.node) {
                        Some(Severity::Error) => ui.label(RichText::new(icons::X_CIRCLE).color(theme.error.c())),
                        Some(Severity::Warning) => ui.label(RichText::new(icons::WARNING).color(theme.warn.c())),
                        Some(Severity::Info) => ui.label(RichText::new(icons::INFO).weak()),
                        None => ui.label(""),
                    };
                    ui.end_row();
                }
            });
        });
    });
    if let Some((n, toggle, focus)) = clicked {
        if toggle {
            o.map.selection.toggle(n);
        } else {
            o.map.selection.set([n]);
        }
        if focus {
            requests.push(PanelRequest::FocusSelection);
        }
    }
    ui.add_space(4.0);
    let n_sel = targets(&FieldToolkitState { all_fields: false, ..Default::default() }, o).len();
    ui.horizontal(|ui| {
        ui.label(RichText::new(t!("Actions apply to")).weak());
        ui.radio_value(&mut st.all_fields, false, t!("Selection ({n_sel})"));
        ui.radio_value(&mut st.all_fields, true, t!("all fields ({})", list.len()));
    });
}

fn create_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, view: &mut FieldViewState, o: &mut OpenMap, keys: &Keybinds) {
    grid(ui, "create", |ui| {
        row(ui, t!("Draw polygon"), t!("Set points by clicking on the terrain; the field node is placed in the center automatically"), |ui| {
            let drawing = view.draw.is_some();
            let label = if drawing { t!("{} Finish drawing", icons::STOP) } else { t!("{} Draw field", icons::PENCIL_SIMPLE_LINE) };
            if ui.selectable_label(drawing, label).clicked() {
                view.draw = if drawing { None } else { Some(Default::default()) };
                view.show_fields = true;
            }
        });
        row(ui, t!("Default field"), t!("Like GE “Create field”: 30 × 30 m, here at the point the camera looks at"), |ui| {
            if ui.button(t!("{} Square 30 × 30 m", icons::SQUARE)).clicked() {
                let center = o.terrain.as_deref().and_then(|t| crate::field_overlay::ray_terrain(t, &view_ray(o)));
                let c = center.unwrap_or(Vec3::ZERO);
                let h = |x: f32, z: f32| o.terrain.as_deref().and_then(|t| t.height_at_world(x, z)).unwrap_or(c.y);
                let pts: Vec<Vec3> = [(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0), (-15.0, 15.0)]
                    .iter()
                    .map(|&(dx, dz)| Vec3::new(c.x + dx, h(c.x + dx, c.z + dz), c.z + dz))
                    .collect();
                let r = o.map.create_field(&pts, c);
                st.message.report(t!("Create field"), r, |n| format!("„{}“", o.map.name(n)));
            }
        });
    });
    if let Some(d) = &view.draw {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new(t!("Drawing mode active – {} point(s) set", d.points.len())).strong());
            ui.label(RichText::new(t!("Left click: set point · double-click or {}: finish · {}: remove last point · {}: cancel",
                keys.text(Command::FieldFinish), keys.text(Command::FieldRemovePoint), keys.text(Command::FieldCancel)
            )).weak());
        });
    }
}

/// Kamera-Strahl durch die Bildmitte (für „Quadrat an der Blickposition“).
fn view_ray(o: &OpenMap) -> crate::picking::Ray {
    o.last_view_ray.unwrap_or(crate::picking::Ray { origin: Vec3::new(0.0, 500.0, 0.0), dir: -Vec3::Y })
}

/// Zielfelder: alle oder die Felder der Auswahl.
fn targets(st: &FieldToolkitState, o: &OpenMap) -> Vec<NodeId> {
    if st.all_fields {
        return o.map.field_set().fields.iter().map(|f| f.node).collect();
    }
    o.map.fields_of(o.map.selection.nodes())
}

/// Hinweis, wenn keine Zielfelder da sind.
fn no_targets_hint(ui: &mut egui::Ui, tg: &[NodeId]) -> bool {
    if tg.is_empty() {
        ui.label(RichText::new(t!("No field selected – choose one in the list, the scenegraph or the viewport (or “all fields” above).")).weak());
    }
    !tg.is_empty()
}

/// Jede Aktion auf alle Zielfelder in einem Undo-Schritt.
fn each(o: &mut OpenMap, tg: &[NodeId], label: &str, f: &mut dyn FnMut(&mut scene::MapDocument, NodeId) -> Result<usize, SceneError>) -> Result<usize, SceneError> {
    o.map.with_transaction(label, |m| {
        let mut n = 0;
        for &t in tg {
            n += f(m, t)?;
        }
        Ok(n)
    })
}

fn shape_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, tg: &[NodeId]) {
    let has = no_targets_hint(ui, tg);
    let terrain = o.terrain.clone();
    let hf = move |x: f32, z: f32| terrain.as_deref().and_then(|t| t.height_at_world(x, z));
    ui.add_enabled_ui(has, |ui| {
        grid(ui, "shape", |ui| {
            row(ui, t!("Field node (pivot)"), t!("Position of the field node; the polygon points stay where they are"), |ui| {
                if ui.button(t!("To center")).on_hover_text(t!("Polygon center on the terrain")).clicked() {
                    let r = each(o, tg, t!("Field pivot"), &mut |m, t| m.center_field_pivot(t, &hf).map(|_| 1));
                    st.message.report(t!("Pivot to center"), r, |n| t!("{n} field(s)"));
                }
                if ui.button(t!("To point 1")).on_hover_text(t!("GE “Adjust field pivot”")).clicked() {
                    let r = each(o, tg, t!("Field pivot"), &mut |m, t| m.adjust_field_pivot(t).map(|_| 1));
                    st.message.report(t!("Pivot to point 1"), r, |n| t!("{n} field(s)"));
                }
            });
            row(ui, t!("Polygon points"), "", |ui| {
                if ui.button(t!("Place on terrain")).on_hover_text(t!("Height of each point = terrain height (GE “align to terrain”)")).clicked() {
                    let r = each(o, tg, t!("Align points"), &mut |m, t| m.align_field_points(t, &hf));
                    st.message.report(t!("Points to terrain"), r, |n| t!("{n} points moved"));
                }
                if ui.button(t!("Renumber")).on_hover_text(t!("point1 … pointN in polygon order")).clicked() {
                    let r = each(o, tg, t!("Rename points"), &mut |m, t| m.rename_field_points(t));
                    st.message.report(t!("Number points"), r, |n| t!("{n} renamed"));
                }
            });
            row(ui, t!("Simplify"), t!("Removes points whose triangle with their neighbors is smaller than the threshold (Visvalingam-Whyatt)"), |ui| {
                ui.add(egui::DragValue::new(&mut st.simplify_threshold).range(0.1..=500.0).speed(0.1).prefix(t!("Threshold ")).suffix(" m²"));
                let thr = st.simplify_threshold;
                if ui.button(t!("Simplify")).clicked() {
                    let r = each(o, tg, t!("Simplify points"), &mut |m, t| m.simplify_field_points(t, thr, &hf));
                    st.message.report(t!("Simplify"), r, |n| t!("{n} points removed"));
                }
            });
            row(ui, t!("Note##text"), t!("Note on the nameIndicator: “Name / x.xx ha”"), |ui| {
                if ui.button(t!("Update name and area")).clicked() {
                    let r = each(o, tg, t!("Notes"), &mut |m, t| m.update_field_note(t).map(usize::from));
                    st.message.report(t!("Notes"), r, |n| t!("{n} changed"));
                }
            });
        });
    });
}

fn names_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, tg: &[NodeId]) {
    grid(ui, "names", |ui| {
        row(ui, t!("Rename"), t!("GE “Rename fields”: fieldNN = farmland ID at the polygon center"), |ui| {
            if ui.add_enabled(!tg.is_empty(), egui::Button::new(t!("By farmland ID"))).clicked() {
                let r = o.map.rename_fields_by_farmland(tg);
                st.message.report(t!("Rename"), r, |n| t!("{n} field(s) renamed"));
            }
        });
        row(ui, t!("Sort"), t!("Always all fields: reading order (rows by z, then by x), names field01…, order; farmland IDs are renumbered to match"), |ui| {
            if ui.button(t!("Sort all fields")).clicked() {
                let r = o.map.sort_fields(st.sort_highest_z_first);
                st.message.report(t!("Sort"), r, |n| t!("{n} fields"));
            }
            ui.checkbox(&mut st.sort_highest_z_first, t!("first row = largest z"));
        });
    });
}

fn paint_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, view: &mut FieldViewState, o: &mut OpenMap, tg: &[NodeId], keys: &Keybinds) {
    let has = no_targets_hint(ui, tg);
    let ground = o.map.plane_def_by_name(GROUND_LAYER);
    let options: Vec<(u32, String)> = ground.as_ref().and_then(|d| d.group("GroundType")).map(|g| g.options.clone()).unwrap_or_default();
    let angle_group = ground.as_ref().and_then(|d| d.group("GroundAngle"));
    let angle_bits = angle_group.map_or(3, |g| g.num_channels).min(8);
    let angle_names: Vec<(u32, String)> = angle_group.map(|g| g.options.clone()).unwrap_or_default();
    // Optionsname aus der i3d, sonst Wert · 180° / 2^Kanäle (GIANTS applyRot)
    let angle_label = |v: u32| match angle_names.iter().find(|x| x.0 == v) {
        Some((_, n)) => format!("{v}: {n}"),
        None => format!("{v}: {:.1}°", v as f32 * 180.0 / (1u32 << angle_bits) as f32),
    };
    ui.add_enabled_ui(has, |ui| {
        grid(ui, "paint", |ui| {
            row(ui, t!("Ground"), t!("GroundType in the polygon (terrainDetail), optionally with working direction (GroundAngle). Visible in the viewport (View → Field ground) and in GE after saving."), |ui| {
                let cur = options.iter().find(|x| x.0 == st.ground_value).map_or(st.ground_value.to_string(), |x| x.1.clone());
                egui::ComboBox::from_id_salt("ground_value").selected_text(cur).show_ui(ui, |ui| {
                    for (v, n) in &options {
                        ui.selectable_value(&mut st.ground_value, *v, format!("{v} {n}"));
                    }
                });
                let cur_angle = st.ground_angle.map_or(t!("Direction unchanged").to_string(), &angle_label);
                egui::ComboBox::from_id_salt("ground_angle").selected_text(cur_angle).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.ground_angle, None, t!("Direction unchanged"));
                    for v in 0..(1u32 << angle_bits) {
                        ui.selectable_value(&mut st.ground_angle, Some(v), angle_label(v));
                    }
                })
                .response
                .on_hover_text(t!("Rotation of the ground texture (furrow/driving direction), channels of the group GroundAngle"));
                if ui.button(t!("Paint")).on_hover_text(t!("GE “Repaint fields”")).clicked() {
                    let r = o.map.paint_field_ground_with_angle(tg, st.ground_value, st.ground_angle);
                    st.message.report(t!("Paint ground"), r, |p| t!("{} px set", p.pixels));
                }
                if ui.button(t!("Delete")).on_hover_text(t!("GroundType = 0 (GE “Clear fields”)")).clicked() {
                    let r = o.map.paint_field_ground(tg, 0);
                    st.message.report(t!("Clear ground"), r, |p| t!("{} px cleared", p.pixels));
                }
            });
            row(ui, t!("Foliage"), t!("Clear all FoliageMultiLayers in the polygon: fruits, meadow, bushes, weeds, stones … (ground stays)"), |ui| {
                if ui.button(t!("{} Clear Foliage", icons::BROOM)).clicked() {
                    let r = o.map.clear_field_foliage(tg);
                    st.message.report(t!("Clear Foliage"), r, |p| reports_text(&p));
                }
            });
            row(ui, t!("Farmland##ground"), t!("GE “Turn fields into farmland”: farmlands = position of the field + 1"), |ui| {
                if ui.button(t!("Paint farmland")).clicked() {
                    let r = o.map.paint_field_farmlands(tg);
                    if r.is_ok() {
                        // Farmlands sind nur über die Anzeige sichtbar → einschalten
                        view.show_farmlands = true;
                    }
                    st.message.report(t!("Paint farmland"), r, |p| t!("{} px – farmland display turned on", p.pixels));
                }
            });
        });
    });
    ui.label(RichText::new(t!("Changes go into the density maps. {} saves, {} undoes them.",
        keys.text(Command::Save), keys.text(Command::Undo)
    )).weak().small());
}

fn start_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, keys: &Keybinds) {
    let cs = &mut o.fields_config;
    if cs.config.is_none() {
        ui.label(RichText::new(cs.error.clone().unwrap_or_else(|| t!("No map XML with <fields filename=…> found next to the i3d.").into())).weak());
        if ui.button(t!("Choose fields.xml…")).clicked() {
            if let Some(p) = crate::file_dialog::FileDialog::new().add_filter("fields.xml", &["xml"]).pick_file() {
                match FieldsConfig::load(&p) {
                    Ok(c) => cs.config = Some(c),
                    Err(e) => cs.error = Some(e.to_string()),
                }
            }
        }
        return;
    }
    let sel = o.map.fields_of(o.map.selection.nodes());
    let set = o.map.field_set();
    let Some(field) = sel.first().and_then(|&n| set.by_node(n)) else {
        ui.label(RichText::new(t!("Select a field. Without an entry a field has no start fruit (default).")).weak());
        return;
    };
    let id = field.index as u32 + 1;
    if cs.fruits.is_none() {
        cs.fruits = Some(fruit_choices(&o.map));
    }
    let fruits = cs.fruits.clone().unwrap_or_default();
    let path = cs.config.as_ref().map(|c| c.path.display().to_string()).unwrap_or_default();
    let config = cs.config.as_mut().expect("geprüft");
    let cur = config.get(id);
    let mut next = cur.clone();
    let attr = |k: &str| field.attribute(k).map(str::to_string);
    let mut angle: i32 = attr("angle").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0) as i32;
    let mut allowed = attr("missionAllowed").as_deref() != Some("false");
    let mut grass = attr("missionOnlyGrass").as_deref() == Some("true");
    let (mut set_angle, mut set_allowed, mut set_grass) = (false, false, false);
    grid(ui, "start", |ui| {
        row(ui, t!("Field"), t!("fieldId = position under the field root + 1 [hypothesis]"), |ui| {
            ui.label(RichText::new(&field.name).strong());
            ui.label(RichText::new(format!("fieldId {id}")).weak());
        });
        row(ui, t!("Start fruit"), t!("Is in the fields.xml"), |ui| {
            let fruit_text = next.as_ref().map_or(t!("none##fruit").to_string(), |s| s.fruit.clone());
            egui::ComboBox::from_id_salt("start_fruit").selected_text(fruit_text).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(next.is_none(), t!("none##fruit")).clicked() {
                    next = None;
                }
                if ui.selectable_label(next.as_ref().is_some_and(|s| s.fruit == "UNKNOWN"), t!("UNKNOWN (ground only)")).clicked() {
                    next = Some(FieldStart { fruit: "UNKNOWN".into(), growth_state: None, ground: next.as_ref().and_then(|s| s.ground.clone()).or(Some("PLOWED".into())) });
                }
                for f in &fruits {
                    if ui.selectable_label(next.as_ref().is_some_and(|s| s.fruit == f.name), &f.name).clicked() {
                        let state = f.states.iter().find(|s| *s == "HARVESTREADY").or(f.states.first()).cloned();
                        next = Some(FieldStart { fruit: f.name.clone(), growth_state: state, ground: Some("HARVEST_READY".into()) });
                    }
                }
            });
        });
        if let Some(s) = &mut next {
            if s.fruit != "UNKNOWN" {
                let states = fruits.iter().find(|f| f.name == s.fruit).map(|f| f.states.clone()).unwrap_or_default();
                row(ui, t!("Growth"), "", |ui| {
                    egui::ComboBox::from_id_salt("start_state").selected_text(s.growth_state.clone().unwrap_or_else(|| "–".into())).show_ui(ui, |ui| {
                        for g in &states {
                            ui.selectable_value(&mut s.growth_state, Some(g.clone()), g);
                        }
                    });
                });
            }
            row(ui, t!("Ground"), "", |ui| {
                egui::ComboBox::from_id_salt("start_ground").selected_text(s.ground.clone().unwrap_or_else(|| "–".into())).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.ground, None, "–");
                    for g in GROUND_TYPES {
                        ui.selectable_value(&mut s.ground, Some((*g).to_string()), *g);
                    }
                });
            });
        }
        row(ui, t!("Field angle"), t!("UserAttribute angle"), |ui| {
            set_angle = ui.add(egui::DragValue::new(&mut angle).range(0..=360).suffix("°")).changed();
        });
        row(ui, t!("Missions"), "UserAttributes missionAllowed / missionOnlyGrass", |ui| {
            set_allowed = ui.checkbox(&mut allowed, t!("allowed")).changed();
            set_grass = ui.checkbox(&mut grass, t!("grass only")).changed();
        });
    });
    if next != cur {
        let r = config.set(id, next.as_ref());
        st.message.report(t!("Start fruit"), r, |_| format!("{} → {}", field.name, next.as_ref().map_or(t!("none##fruit").into(), |s| s.fruit.clone())));
    }
    let dirty = config.dirty;
    let node = field.node;
    if set_angle {
        let r = o.map.set_field_attribute(node, "angle", "integer", &angle.to_string());
        st.message.report(t!("Field angle"), r, |_| angle.to_string());
    }
    if set_allowed {
        let r = o.map.set_field_attribute(node, "missionAllowed", "boolean", &allowed.to_string());
        st.message.report(t!("Missions allowed"), r, |_| allowed.to_string());
    }
    if set_grass {
        let r = o.map.set_field_attribute(node, "missionOnlyGrass", "boolean", &grass.to_string());
        st.message.report(t!("grass missions only"), r, |_| grass.to_string());
    }
    let note = if dirty { t!("{path} – changed, saved with {}", keys.text(Command::Save)) } else { path };
    ui.label(RichText::new(note).weak().small());
}

fn validate_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    ui.horizontal(|ui| {
        let what = if st.all_fields { t!("all fields") } else { t!("Selection") };
        if ui.button(t!("{} Validate ({what})", icons::CHECK_CIRCLE)).on_hover_text(t!("Polygon, farmland assignment, overlap with other farmlands, names")).clicked() {
            let tg = (!st.all_fields).then(|| targets(st, o));
            match o.map.validate_fields(tg.as_deref()) {
                Ok(i) => {
                    let errors = i.iter().filter(|x| x.severity == Severity::Error).count();
                    let warnings = i.iter().filter(|x| x.severity == Severity::Warning).count();
                    let msg = t!("{errors} errors, {warnings} warnings, {} notes", i.len() - errors - warnings);
                    tracing::info!(success = errors == 0, "{}", t!("Field validation: {msg}"));
                    st.message.0 = Some((errors == 0, t!("Validation: {msg}")));
                    st.issues = i;
                    st.issues_revision = Some(o.map.revision());
                }
                Err(e) => st.message.fail(t!("Validation: {e}")),
            }
        }
        if st.issues_revision.is_some_and(|r| r != o.map.revision()) {
            ui.label(RichText::new("veraltet").weak()).on_hover_text(t!("Map changed since the check"));
        }
    });
    if st.issues_revision.is_some() && st.issues.is_empty() {
        ui.label(RichText::new(t!("{} No problems found", icons::CHECK)).weak());
    }
    let mut action: Option<(NodeId, IssueKind)> = None;
    let mut select: Option<NodeId> = None;
    for i in &st.issues {
        ui.horizontal(|ui| {
            let (icon, c) = match i.severity {
                Severity::Error => (icons::X_CIRCLE, theme.error.c()),
                Severity::Warning => (icons::WARNING, theme.warn.c()),
                Severity::Info => (icons::INFO, theme.text.c().gamma_multiply(0.6)),
            };
            ui.label(RichText::new(icon).color(c));
            if ui.link(&i.text).on_hover_text(t!("Select and fly to")).clicked() {
                select = Some(match i.kind {
                    IssueKind::DuplicatePoint { point } => point,
                    _ => i.field,
                });
            }
            let fix = match i.kind {
                IssueKind::TooDense { .. } => Some(t!("Simplify")),
                IssueKind::NodeOutsidePolygon => Some(t!("Node to center")),
                _ => None,
            };
            if let Some(label) = fix {
                if ui.small_button(label).clicked() {
                    action = Some((i.field, i.kind.clone()));
                }
            }
        });
    }
    if let Some(n) = select {
        o.map.selection.set([n]);
        requests.push(PanelRequest::FocusSelection);
    }
    if let Some((f, kind)) = action {
        let terrain = o.terrain.clone();
        let hf = move |x: f32, z: f32| terrain.as_deref().and_then(|t| t.height_at_world(x, z));
        match kind {
            IssueKind::TooDense { .. } => {
                let r = o.map.simplify_field_points(f, st.simplify_threshold, &hf);
                st.message.report(t!("Simplify points"), r, |n| t!("{n} points removed"));
            }
            _ => {
                let r = o.map.center_field_pivot(f, &hf);
                st.message.report(t!("Node to center"), r, |_| t!("moved").into());
            }
        }
        st.issues.retain(|i| !(i.field == f && i.kind == kind));
    }
}

fn display_section(ui: &mut egui::Ui, view: &mut FieldViewState, o: &mut OpenMap) {
    grid(ui, "display", |ui| {
        row(ui, t!("Fields"), t!("Area, outline, points, name and ha"), |ui| {
            ui.checkbox(&mut view.show_fields, t!("show"));
            ui.add_enabled(view.show_fields, egui::Checkbox::new(&mut view.show_safety_frame, t!("3 m safety margin")));
        });
        row(ui, t!("Farmlands"), t!("Farmland IDs as colored areas on the whole map"), |ui| {
            if ui.checkbox(&mut view.show_farmlands, t!("show")).changed() && view.show_farmlands {
                if let Some(d) = o.map.plane_def_by_name(FARMLAND_LAYER) {
                    if let Err(e) = o.map.load_plane(d.file_id) {
                        tracing::error!("{}", t!("Load farmlands: {e}"));
                    }
                }
            }
        });
    });
    ui.label(
        RichText::new(t!("The overlay is only visible while this window is open. Clicking a polygon point selects the point (then move it with the gizmo), clicking the field name selects the field."))
            .weak()
            .small(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files/>
  <Scene>
    <TransformGroup name="gameplay" nodeId="1"/>
  </Scene>
</i3D>
"#;

    fn open_map() -> OpenMap {
        let doc = i3dxml::Document::parse(MAP).unwrap();
        let map = scene::MapDocument::from_document(doc, Some("D:/maps/t/t.i3d".into()), scene::PathConfig::with_game_dir("G:/game"));
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() }
    }

    /// Fenster mit und ohne Felder/Auswahl zeichnen (kein Absturz), Schaltfläche „Quadrat“ legt ein Feld an.
    #[test]
    fn toolkit_window_renders_and_creates_square_field() {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut st = FieldToolkitState::default();
        let mut view = FieldViewState::new();
        let mut o = open_map();
        let mut requests = Vec::new();
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 1400.0)));
        let mut frame = |events: Vec<egui::Event>, st: &mut FieldToolkitState, view: &mut FieldViewState, o: &mut OpenMap| {
            ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |root| {
                ui(root, st, view, Some(o), &theme, &mut requests, &Keybinds::default());
            })
        };
        let out = frame(Vec::new(), &mut st, &mut view, &mut o);
        let pos = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().contains("Square 30") => Some(t.visual_bounding_rect().center()),
                _ => None,
            })
            .expect("Schaltfläche Quadrat");
        let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(vec![egui::Event::PointerMoved(pos), click(true)], &mut st, &mut view, &mut o);
        frame(vec![click(false)], &mut st, &mut view, &mut o);
        let set = o.map.field_set();
        assert_eq!(set.fields.len(), 1, "{:?}", st.message);
        assert!((set.fields[0].area_ha() - 0.09).abs() < 1e-3);
        // mit Auswahl (Startfrucht-/Attributbereich) erneut zeichnen
        frame(Vec::new(), &mut st, &mut view, &mut o);
        frame(Vec::new(), &mut st, &mut view, &mut o);
    }
}
