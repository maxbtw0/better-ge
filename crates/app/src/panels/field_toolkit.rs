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
    pub message: Option<(bool, String)>,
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
            message: None,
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
fn report<T>(st: &mut FieldToolkitState, what: &str, r: Result<T, SceneError>, ok: impl FnOnce(T) -> String) {
    match r {
        Ok(v) => {
            let msg = ok(v);
            tracing::info!(success = true, "{what}: {msg}");
            st.message = Some((true, format!("{what}: {msg}")));
        }
        Err(e) => {
            tracing::error!("{what}: {e}");
            st.message = Some((false, format!("{what}: {e}")));
        }
    }
}

fn reports_text(r: &[PaintReport]) -> String {
    r.iter().map(|p| format!("{} {} px", p.plane, p.pixels)).collect::<Vec<_>>().join(", ")
}

/// Breite der Beschriftungsspalte in den Abschnitten.
const LABEL_WIDTH: f32 = 120.0;

/// Einklappbarer Abschnitt (Zustand merkt sich egui).
fn section(ui: &mut egui::Ui, id: &str, title: String, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt(("field_toolkit", id)).default_open(open).show(ui, |ui| {
        ui.add_space(2.0);
        add(ui);
        ui.add_space(4.0);
    });
}

/// Zeile „Beschriftung | Bedienelemente“ in einem Abschnitts-Grid.
fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    let r = ui.add_sized([LABEL_WIDTH, ui.spacing().interact_size.y], egui::Label::new(RichText::new(label).weak()).truncate());
    if !hint.is_empty() {
        r.on_hover_text(hint);
    }
    ui.horizontal_wrapped(add);
    ui.end_row();
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(("field_toolkit_grid", id)).num_columns(2).spacing([10.0, 6.0]).show(ui, add);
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
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    let rev = crate::field_overlay::fields_revision(&o.map);
    if st.list.as_ref().is_none_or(|(r, _)| *r != rev) {
        st.list = Some((rev, rows(o)));
    }
    o.fields_config.ensure(&o.map);
    if let Some(n) = view.created.take() {
        st.message = Some((true, format!("Feld „{}“ gezeichnet", o.map.name(n))));
    }
    header(ui, st, o, theme);
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        section(ui, "list", format!("{} Felder", icons::LIST_BULLETS), true, |ui| list_section(ui, st, o, theme, requests, keys));
        section(ui, "create", format!("{} Neues Feld", icons::PLUS_CIRCLE), true, |ui| create_section(ui, st, view, o, keys));
        let tg = targets(st, o);
        section(ui, "shape", format!("{} Form & Punkte", icons::POLYGON), true, |ui| shape_section(ui, st, o, &tg));
        section(ui, "names", format!("{} Namen & Reihenfolge", icons::SORT_ASCENDING), false, |ui| names_section(ui, st, o, &tg));
        section(ui, "paint", format!("{} Karte bemalen", icons::PAINT_BRUSH), true, |ui| paint_section(ui, st, view, o, &tg, keys));
        section(ui, "start", format!("{} Startfrucht & Missionen", icons::PLANT), false, |ui| start_section(ui, st, o, keys));
        section(ui, "validate", format!("{} Prüfen", icons::CHECK_CIRCLE), false, |ui| validate_section(ui, st, o, theme, requests));
        section(ui, "display", format!("{} Anzeige im Viewport", icons::EYE), false, |ui| display_section(ui, view, o));
    });
}

/// Fester Kopf: Übersicht + letzte Meldung.
fn header(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, theme: &Theme) {
    let (n, ha) = st.list.as_ref().map_or((0, 0.0), |(_, r)| (r.len(), r.iter().map(|x| x.ha).sum::<f32>()));
    ui.horizontal(|ui| match o.map.fields_root() {
        Some(r) => {
            ui.label(RichText::new(format!("{n} Felder · {ha:.2} ha")).strong());
            ui.label(RichText::new(format!("unter „{}“", o.map.name(r))).weak());
        }
        None => {
            ui.label(RichText::new(format!("{} Keine Feld-Wurzel in dieser Map", icons::WARNING)).color(theme.warn.c()));
            if ui.button("Feld-Wurzel erstellen").on_hover_text("Node „fields“ unter „gameplay“ mit onCreate = FieldUtil.onCreate").clicked() {
                let r = o.map.create_fields_root();
                report(st, "Feld-Wurzel", r, |n| format!("„{}“ erstellt", o.map.name(n)));
            }
        }
    });
    if let Some((ok, msg)) = &st.message {
        let (icon, c) = if *ok { (icons::CHECK, theme.text.c().gamma_multiply(0.75)) } else { (icons::X_CIRCLE, theme.error.c()) };
        ui.add(egui::Label::new(RichText::new(format!("{icon} {msg}")).color(c).small()).truncate()).on_hover_text(msg);
    }
}

fn list_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>, keys: &Keybinds) {
    let Some((_, list)) = &st.list else { return };
    if list.is_empty() {
        ui.label(RichText::new("Noch keine Felder – unter „Neues Feld“ zeichnen.").weak());
        return;
    }
    let selected: Vec<NodeId> = o.map.selection.nodes().iter().filter_map(|&n| o.map.field_of(n)).collect();
    let cfg = o.fields_config.config.as_ref();
    let issue_of = |n: NodeId| st.issues.iter().filter(|i| i.field == n).map(|i| i.severity).max();
    let mut clicked: Option<(NodeId, bool, bool)> = None;
    egui::Frame::group(ui.style()).inner_margin(4.0).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("field_list").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("field_grid").striped(true).num_columns(6).spacing([14.0, 3.0]).show(ui, |ui| {
                for h in ["Feld", "Fläche", "Punkte", "Farmland", "Startfrucht", ""] {
                    ui.label(RichText::new(h).weak().small());
                }
                ui.end_row();
                for r in list {
                    let sel = selected.contains(&r.node);
                    let modifier = keys.modifier(Gesture::ToggleSelection).label();
                    let resp = ui.selectable_label(sel, &r.name).on_hover_text(format!("Klick: auswählen · {modifier}+Klick: hinzufügen · Doppelklick: hinfliegen"));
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
                    ui.label(start.map_or_else(|| RichText::new("keine").weak(), |s| RichText::new(s.fruit)));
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
        ui.label(RichText::new("Aktionen gelten für").weak());
        ui.radio_value(&mut st.all_fields, false, format!("Auswahl ({n_sel})"));
        ui.radio_value(&mut st.all_fields, true, format!("alle Felder ({})", list.len()));
    });
}

fn create_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, view: &mut FieldViewState, o: &mut OpenMap, keys: &Keybinds) {
    grid(ui, "create", |ui| {
        row(ui, "Polygon zeichnen", "Punkte per Klick aufs Terrain setzen; der Feld-Node kommt automatisch in die Mitte", |ui| {
            let drawing = view.draw.is_some();
            let label = if drawing { format!("{} Zeichnen beenden", icons::STOP) } else { format!("{} Feld zeichnen", icons::PENCIL_SIMPLE_LINE) };
            if ui.selectable_label(drawing, label).clicked() {
                view.draw = if drawing { None } else { Some(Default::default()) };
                view.show_fields = true;
            }
        });
        row(ui, "Standardfeld", "Wie GE „Feld erstellen“: 30 × 30 m, hier an der Blickposition der Kamera", |ui| {
            if ui.button(format!("{} Quadrat 30 × 30 m", icons::SQUARE)).clicked() {
                let center = o.terrain.as_deref().and_then(|t| crate::field_overlay::ray_terrain(t, &view_ray(o)));
                let c = center.unwrap_or(Vec3::ZERO);
                let h = |x: f32, z: f32| o.terrain.as_deref().and_then(|t| t.height_at_world(x, z)).unwrap_or(c.y);
                let pts: Vec<Vec3> = [(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0), (-15.0, 15.0)]
                    .iter()
                    .map(|&(dx, dz)| Vec3::new(c.x + dx, h(c.x + dx, c.z + dz), c.z + dz))
                    .collect();
                let r = o.map.create_field(&pts, c);
                report(st, "Feld erstellen", r, |n| format!("„{}“", o.map.name(n)));
            }
        });
    });
    if let Some(d) = &view.draw {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new(format!("Zeichenmodus aktiv – {} Punkt(e) gesetzt", d.points.len())).strong());
            ui.label(RichText::new(format!(
                "Linksklick: Punkt setzen · Doppelklick oder {}: fertig · {}: letzten Punkt entfernen · {}: abbrechen",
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
    let mut v: Vec<NodeId> = o.map.selection.nodes().iter().filter_map(|&n| o.map.field_of(n)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Hinweis, wenn keine Zielfelder da sind.
fn no_targets_hint(ui: &mut egui::Ui, tg: &[NodeId]) -> bool {
    if tg.is_empty() {
        ui.label(RichText::new("Kein Feld ausgewählt – in der Liste, im Scenegraph oder im Viewport wählen (oder oben „alle Felder“).").weak());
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
            row(ui, "Feld-Node (Pivot)", "Lage des Feld-Nodes; die Polygonpunkte bleiben, wo sie sind", |ui| {
                if ui.button("In die Mitte").on_hover_text("Polygon-Mitte auf dem Terrain").clicked() {
                    let r = each(o, tg, "Feld-Pivot", &mut |m, t| m.center_field_pivot(t, &hf).map(|_| 1));
                    report(st, "Pivot in die Mitte", r, |n| format!("{n} Feld(er)"));
                }
                if ui.button("Auf Punkt 1").on_hover_text("GE „Feld-Pivot anpassen“").clicked() {
                    let r = each(o, tg, "Feld-Pivot", &mut |m, t| m.adjust_field_pivot(t).map(|_| 1));
                    report(st, "Pivot auf Punkt 1", r, |n| format!("{n} Feld(er)"));
                }
            });
            row(ui, "Polygonpunkte", "", |ui| {
                if ui.button("Aufs Terrain setzen").on_hover_text("Höhe jedes Punkts = Terrainhöhe (GE „am Gelände ausrichten“)").clicked() {
                    let r = each(o, tg, "Punkte ausrichten", &mut |m, t| m.align_field_points(t, &hf));
                    report(st, "Punkte aufs Terrain", r, |n| format!("{n} Punkte verschoben"));
                }
                if ui.button("Neu nummerieren").on_hover_text("point1 … pointN in Polygonreihenfolge").clicked() {
                    let r = each(o, tg, "Punkte umbenennen", &mut |m, t| m.rename_field_points(t));
                    report(st, "Punkte nummerieren", r, |n| format!("{n} umbenannt"));
                }
            });
            row(ui, "Vereinfachen", "Entfernt Punkte, deren Dreieck mit den Nachbarn kleiner als die Schwelle ist (Visvalingam-Whyatt)", |ui| {
                ui.add(egui::DragValue::new(&mut st.simplify_threshold).range(0.1..=500.0).speed(0.1).prefix("Schwelle ").suffix(" m²"));
                let thr = st.simplify_threshold;
                if ui.button("Vereinfachen").clicked() {
                    let r = each(o, tg, "Punkte vereinfachen", &mut |m, t| m.simplify_field_points(t, thr, &hf));
                    report(st, "Vereinfachen", r, |n| format!("{n} Punkte entfernt"));
                }
            });
            row(ui, "Notiz", "Note am nameIndicator: „Name / x.xx ha“", |ui| {
                if ui.button("Name und Fläche aktualisieren").clicked() {
                    let r = each(o, tg, "Notizen", &mut |m, t| m.update_field_note(t).map(usize::from));
                    report(st, "Notizen", r, |n| format!("{n} geändert"));
                }
            });
        });
    });
}

fn names_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, tg: &[NodeId]) {
    grid(ui, "names", |ui| {
        row(ui, "Umbenennen", "GE „Felder umbenennen“: fieldNN = Farmland-ID in der Polygon-Mitte", |ui| {
            if ui.add_enabled(!tg.is_empty(), egui::Button::new("Nach Farmland-ID")).clicked() {
                let r = o.map.rename_fields_by_farmland(tg);
                report(st, "Umbenennen", r, |n| format!("{n} Feld(er) umbenannt"));
            }
        });
        row(ui, "Sortieren", "Immer alle Felder: Leserichtung (Zeilen nach z, darin nach x), Namen field01…, Reihenfolge; Farmland-IDs werden passend umnummeriert", |ui| {
            if ui.button("Alle Felder sortieren").clicked() {
                let r = o.map.sort_fields(st.sort_highest_z_first);
                report(st, "Sortieren", r, |n| format!("{n} Felder"));
            }
            ui.checkbox(&mut st.sort_highest_z_first, "erste Zeile = größtes z");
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
            row(ui, "Boden", "GroundType im Polygon (terrainDetail), optional mit Bearbeitungsrichtung (GroundAngle). Sichtbar im Viewport (Ansicht → Feldboden) und nach dem Speichern im GE.", |ui| {
                let cur = options.iter().find(|x| x.0 == st.ground_value).map_or(st.ground_value.to_string(), |x| x.1.clone());
                egui::ComboBox::from_id_salt("ground_value").selected_text(cur).show_ui(ui, |ui| {
                    for (v, n) in &options {
                        ui.selectable_value(&mut st.ground_value, *v, format!("{v} {n}"));
                    }
                });
                let cur_angle = st.ground_angle.map_or("Richtung unverändert".to_string(), &angle_label);
                egui::ComboBox::from_id_salt("ground_angle").selected_text(cur_angle).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.ground_angle, None, "Richtung unverändert");
                    for v in 0..(1u32 << angle_bits) {
                        ui.selectable_value(&mut st.ground_angle, Some(v), angle_label(v));
                    }
                })
                .response
                .on_hover_text("Drehung der Bodentextur (Furchen-/Fahrrichtung), Kanäle der Gruppe GroundAngle");
                if ui.button("Malen").on_hover_text("GE „Felder neu malen“").clicked() {
                    let r = o.map.paint_field_ground_with_angle(tg, st.ground_value, st.ground_angle);
                    report(st, "Boden malen", r, |p| format!("{} px gesetzt", p.pixels));
                }
                if ui.button("Löschen").on_hover_text("GroundType = 0 (GE „Felder löschen“)").clicked() {
                    let r = o.map.paint_field_ground(tg, 0);
                    report(st, "Boden löschen", r, |p| format!("{} px gelöscht", p.pixels));
                }
            });
            row(ui, "Foliage", "Alle FoliageMultiLayer im Polygon leeren: Früchte, Wiese, Büsche, Unkraut, Steine … (Boden bleibt)", |ui| {
                if ui.button(format!("{} Clear Foliage", icons::BROOM)).clicked() {
                    let r = o.map.clear_field_foliage(tg);
                    report(st, "Clear Foliage", r, |p| reports_text(&p));
                }
            });
            row(ui, "Ackerland", "GE „Felder in Ackerland verwandeln“: farmlands = Position des Felds + 1", |ui| {
                if ui.button("Farmland malen").clicked() {
                    let r = o.map.paint_field_farmlands(tg);
                    if r.is_ok() {
                        // Farmlands sind nur über die Anzeige sichtbar → einschalten
                        view.show_farmlands = true;
                    }
                    report(st, "Farmland malen", r, |p| format!("{} px – Farmland-Anzeige eingeschaltet", p.pixels));
                }
            });
        });
    });
    ui.label(RichText::new(format!(
        "Änderungen landen in den Density Maps. {} speichert, {} macht sie rückgängig.",
        keys.text(Command::Save), keys.text(Command::Undo)
    )).weak().small());
}

fn start_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, keys: &Keybinds) {
    let cs = &mut o.fields_config;
    if cs.config.is_none() {
        ui.label(RichText::new(cs.error.clone().unwrap_or_else(|| "Keine Map-XML mit <fields filename=…> neben der i3d gefunden.".into())).weak());
        if ui.button("fields.xml wählen…").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("fields.xml", &["xml"]).pick_file() {
                match FieldsConfig::load(&p) {
                    Ok(c) => cs.config = Some(c),
                    Err(e) => cs.error = Some(e.to_string()),
                }
            }
        }
        return;
    }
    let sel: Vec<NodeId> = o.map.selection.nodes().iter().filter_map(|&n| o.map.field_of(n)).collect();
    let set = o.map.field_set();
    let Some(field) = sel.first().and_then(|&n| set.by_node(n)) else {
        ui.label(RichText::new("Ein Feld auswählen. Ohne Eintrag hat ein Feld keine Startfrucht (Standard).").weak());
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
        row(ui, "Feld", "fieldId = Position unter der Feld-Wurzel + 1 [Hypothese]", |ui| {
            ui.label(RichText::new(&field.name).strong());
            ui.label(RichText::new(format!("fieldId {id}")).weak());
        });
        row(ui, "Startfrucht", "Steht in der fields.xml", |ui| {
            let fruit_text = next.as_ref().map_or("keine".to_string(), |s| s.fruit.clone());
            egui::ComboBox::from_id_salt("start_fruit").selected_text(fruit_text).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(next.is_none(), "keine").clicked() {
                    next = None;
                }
                if ui.selectable_label(next.as_ref().is_some_and(|s| s.fruit == "UNKNOWN"), "UNKNOWN (nur Boden)").clicked() {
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
                row(ui, "Wachstum", "", |ui| {
                    egui::ComboBox::from_id_salt("start_state").selected_text(s.growth_state.clone().unwrap_or_else(|| "–".into())).show_ui(ui, |ui| {
                        for g in &states {
                            ui.selectable_value(&mut s.growth_state, Some(g.clone()), g);
                        }
                    });
                });
            }
            row(ui, "Boden", "", |ui| {
                egui::ComboBox::from_id_salt("start_ground").selected_text(s.ground.clone().unwrap_or_else(|| "–".into())).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.ground, None, "–");
                    for g in GROUND_TYPES {
                        ui.selectable_value(&mut s.ground, Some((*g).to_string()), *g);
                    }
                });
            });
        }
        row(ui, "Feldwinkel", "UserAttribute angle", |ui| {
            set_angle = ui.add(egui::DragValue::new(&mut angle).range(0..=360).suffix("°")).changed();
        });
        row(ui, "Missionen", "UserAttributes missionAllowed / missionOnlyGrass", |ui| {
            set_allowed = ui.checkbox(&mut allowed, "erlaubt").changed();
            set_grass = ui.checkbox(&mut grass, "nur Gras").changed();
        });
    });
    if next != cur {
        let r = config.set(id, next.as_ref());
        report(st, "Startfrucht", r, |_| format!("{} → {}", field.name, next.as_ref().map_or("keine".into(), |s| s.fruit.clone())));
    }
    let dirty = config.dirty;
    let node = field.node;
    if set_angle {
        let r = o.map.set_field_attribute(node, "angle", "integer", &angle.to_string());
        report(st, "Feldwinkel", r, |_| angle.to_string());
    }
    if set_allowed {
        let r = o.map.set_field_attribute(node, "missionAllowed", "boolean", &allowed.to_string());
        report(st, "Missionen erlaubt", r, |_| allowed.to_string());
    }
    if set_grass {
        let r = o.map.set_field_attribute(node, "missionOnlyGrass", "boolean", &grass.to_string());
        report(st, "nur Gras-Missionen", r, |_| grass.to_string());
    }
    let note = if dirty { format!("{path} – geändert, wird mit {} gespeichert", keys.text(Command::Save)) } else { path };
    ui.label(RichText::new(note).weak().small());
}

fn validate_section(ui: &mut egui::Ui, st: &mut FieldToolkitState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    ui.horizontal(|ui| {
        let what = if st.all_fields { "alle Felder" } else { "Auswahl" };
        if ui.button(format!("{} Validieren ({what})", icons::CHECK_CIRCLE)).on_hover_text("Polygon, Farmland-Zuordnung, Überschneidung mit fremden Farmlands, Namen").clicked() {
            let tg = (!st.all_fields).then(|| targets(st, o));
            match o.map.validate_fields(tg.as_deref()) {
                Ok(i) => {
                    let errors = i.iter().filter(|x| x.severity == Severity::Error).count();
                    let warnings = i.iter().filter(|x| x.severity == Severity::Warning).count();
                    let msg = format!("{errors} Fehler, {warnings} Warnungen, {} Hinweise", i.len() - errors - warnings);
                    tracing::info!(success = errors == 0, "Feldvalidierung: {msg}");
                    st.message = Some((errors == 0, format!("Validierung: {msg}")));
                    st.issues = i;
                    st.issues_revision = Some(o.map.revision());
                }
                Err(e) => report::<()>(st, "Validierung", Err(e), |_| String::new()),
            }
        }
        if st.issues_revision.is_some_and(|r| r != o.map.revision()) {
            ui.label(RichText::new("veraltet").weak()).on_hover_text("Map seit der Prüfung geändert");
        }
    });
    if st.issues_revision.is_some() && st.issues.is_empty() {
        ui.label(RichText::new(format!("{} Keine Probleme gefunden", icons::CHECK)).weak());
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
            if ui.link(&i.text).on_hover_text("Auswählen und hinfliegen").clicked() {
                select = Some(match i.kind {
                    IssueKind::DuplicatePoint { point } => point,
                    _ => i.field,
                });
            }
            let fix = match i.kind {
                IssueKind::TooDense { .. } => Some("Vereinfachen"),
                IssueKind::NodeOutsidePolygon => Some("Node in die Mitte"),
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
                report(st, "Punkte vereinfachen", r, |n| format!("{n} Punkte entfernt"));
            }
            _ => {
                let r = o.map.center_field_pivot(f, &hf);
                report(st, "Node in die Mitte", r, |_| "verschoben".into());
            }
        }
        st.issues.retain(|i| !(i.field == f && i.kind == kind));
    }
}

fn display_section(ui: &mut egui::Ui, view: &mut FieldViewState, o: &mut OpenMap) {
    grid(ui, "display", |ui| {
        row(ui, "Felder", "Fläche, Umriss, Punkte, Name und ha", |ui| {
            ui.checkbox(&mut view.show_fields, "anzeigen");
            ui.add_enabled(view.show_fields, egui::Checkbox::new(&mut view.show_safety_frame, "3-m-Sicherheitsrand"));
        });
        row(ui, "Farmlands", "Farmland-IDs als Farbflächen im Umkreis von 120 m um die Kamera", |ui| {
            if ui.checkbox(&mut view.show_farmlands, "anzeigen").changed() && view.show_farmlands {
                if let Some(d) = o.map.plane_def_by_name(FARMLAND_LAYER) {
                    if let Err(e) = o.map.load_plane(d.file_id) {
                        tracing::error!("farmlands laden: {e}");
                    }
                }
            }
        });
    });
    ui.label(
        RichText::new("Das Overlay ist nur sichtbar, solange dieses Fenster offen ist. Klick auf einen Polygonpunkt wählt den Punkt (dann mit dem Gizmo verschieben), Klick auf den Feldnamen wählt das Feld.")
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
                egui::Shape::Text(t) if t.galley.text().contains("Quadrat 30") => Some(t.visual_bounding_rect().center()),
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
