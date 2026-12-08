//! Attribute des primär ausgewählten Nodes: Allgemein, Transform (DragValues, ein Undo-Schritt pro Drag)
//! und alle XML-Attribute generisch editierbar. Alle Änderungen laufen über Commands.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::{Command, MapDocument, NodeId, Transform};

use crate::scene_model::kind_icon;
use crate::theme::Theme;

#[derive(Default)]
pub struct AttributesState {
    new_name: String,
    new_value: String,
}

fn run<T>(r: Result<T, scene::SceneError>) {
    if let Err(e) = r {
        tracing::error!("{e}");
    }
}

/// Einzeiliges Textfeld, das erst bei Enter/Fokusverlust einen Wert liefert (Esc verwirft).
pub fn commit_edit(ui: &mut egui::Ui, id: egui::Id, current: &str, width: f32) -> Option<String> {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut buf = if focused { ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.to_string()) } else { current.to_string() };
    let r = ui.add(egui::TextEdit::singleline(&mut buf).id(id).desired_width(width));
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !esc && buf != current {
            return Some(buf);
        }
    }
    None
}

pub fn ui(ui: &mut egui::Ui, st: &mut AttributesState, map: Option<&mut MapDocument>, theme: &Theme) {
    let Some(map) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine Map geladen").color(theme.text_weak.c()));
        return;
    };
    let Some(node) = map.selection.primary().filter(|&n| !map.document().is_removed(n)) else {
        ui.add_space(8.0);
        ui.label(RichText::new("Kein Objekt ausgewählt").color(theme.text_weak.c()));
        return;
    };
    let is_node = map.is_node(node);
    egui::ScrollArea::vertical().id_salt("attributes").auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(kind_icon(map.kind(node))).size(theme.font_size + 4.0));
            let name = map.name(node);
            ui.label(RichText::new(if name.is_empty() { "–".to_string() } else { name }).strong().size(theme.font_size + 2.0));
            if map.selection.len() > 1 {
                ui.label(RichText::new(format!("(+{} weitere)", map.selection.len() - 1)).color(theme.text_weak.c()));
            }
        });
        ui.add_space(4.0);

        egui::CollapsingHeader::new("Allgemein").default_open(true).show(ui, |ui| {
            egui::Grid::new("attr-general").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                ui.label("Name");
                let name = map.name(node);
                if let Some(v) = commit_edit(ui, ui.id().with(("name", node)), &name, 200.0) {
                    run(map.execute(Command::Rename { node, name: v }));
                }
                ui.end_row();
                ui.label("Typ");
                ui.label(map.tag(node).to_string());
                ui.end_row();
                ui.label("nodeId");
                ui.label(RichText::new(map.node_id_attr(node).map_or("–".into(), |v| v.to_string())).monospace());
                ui.end_row();
                if is_node {
                    ui.label("Parent");
                    ui.label(map.parent(node).map_or("Scene".to_string(), |p| map.name(p)));
                    ui.end_row();
                    ui.label("Sichtbar");
                    let mut vis = map.own_visibility(node);
                    if ui.checkbox(&mut vis, "").changed() {
                        run(map.execute(Command::SetVisibility { node, visible: vis }));
                    }
                    if vis && !map.is_visible(node) {
                        ui.label(RichText::new("(Vorfahr ausgeblendet)").color(theme.text_weak.c()));
                    }
                    ui.end_row();
                }
            });
        });

        if is_node {
            egui::CollapsingHeader::new("Transform").default_open(true).show(ui, |ui| {
                egui::Grid::new("attr-transform").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
                    let t = map.local_transform(node);
                    let mut nt = t;
                    let mut ev = DragEvents::default();
                    vec3_row(ui, "Translation", &mut nt.translation, 0.1, theme, &mut ev);
                    vec3_row(ui, "Rotation", &mut nt.rotation_deg, 1.0, theme, &mut ev);
                    vec3_row(ui, "Skalierung", &mut nt.scale, 0.01, theme, &mut ev);
                    apply_transform_edit(map, node, nt, ev);
                });
            });
        }

        egui::CollapsingHeader::new(format!("XML-Attribute ({})", map.attrs(node).len())).default_open(true).show(ui, |ui| {
            let name_w = 130.0;
            let w = (ui.available_width() - name_w - 40.0).max(80.0);
            for (k, v) in map.attrs(node) {
                ui.horizontal(|ui| {
                    ui.add_sized([name_w, ui.spacing().interact_size.y], egui::Label::new(RichText::new(&k).monospace()).truncate());
                    if let Some(nv) = commit_edit(ui, ui.id().with(("xml", node, &k)), &v, w) {
                        run(map.execute(Command::SetAttribute { node, name: k.clone(), value: Some(nv) }));
                    }
                    if ui.small_button(icons::X).on_hover_text("Attribut entfernen").clicked() {
                        run(map.execute(Command::SetAttribute { node, name: k.clone(), value: None }));
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut st.new_name).hint_text("Name").desired_width(name_w));
                ui.add(egui::TextEdit::singleline(&mut st.new_value).hint_text("Wert").desired_width(w));
                let valid = is_xml_name(st.new_name.trim());
                if ui.add_enabled(valid, egui::Button::new(icons::PLUS).small()).on_hover_text("Attribut setzen").clicked() {
                    run(map.execute(Command::SetAttribute {
                        node,
                        name: st.new_name.trim().to_string(),
                        value: Some(std::mem::take(&mut st.new_value)),
                    }));
                    st.new_name.clear();
                }
            });
        });
    });
}

/// Drag-Zustand der Transform-Felder in einem Frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragEvents {
    pub started: bool,
    pub changed: bool,
    pub stopped: bool,
}

/// Wendet eine Transform-Änderung an: Drag-Beginn öffnet eine Transaktion, Drag-Ende schließt sie
/// (ein Undo-Schritt pro Drag); Tastatureingabe ohne Drag ist ein eigener Schritt.
pub fn apply_transform_edit(map: &mut MapDocument, node: NodeId, t: Transform, ev: DragEvents) {
    if ev.started {
        map.begin_transaction("Transformieren");
    }
    if ev.changed {
        run(map.execute(Command::SetTransform { node, transform: t }));
    }
    if ev.stopped {
        map.commit_transaction();
    }
}

fn is_xml_name(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|ch| ch.is_ascii_alphanumeric() || "_-.:".contains(ch))
}

fn vec3_row(ui: &mut egui::Ui, label: &str, v: &mut scene::glam::Vec3, speed: f64, theme: &Theme, ev: &mut DragEvents) {
    ui.label(label);
    let colors = [theme.error.c(), egui::Color32::from_rgb(90, 190, 90), theme.accent.c()];
    for (i, color) in colors.into_iter().enumerate() {
        ui.horizontal(|ui| {
            // Farbiger Achsenstrich wie im GE (rot/grün/blau).
            let (r, _) = ui.allocate_exact_size(egui::vec2(2.0, ui.spacing().interact_size.y), egui::Sense::hover());
            ui.painter().rect_filled(r, 0.0, color);
            let r = ui.add(egui::DragValue::new(&mut v[i]).speed(speed).max_decimals(4).min_decimals(1));
            ev.started |= r.drag_started();
            ev.changed |= r.changed();
            ev.stopped |= r.drag_stopped();
        });
    }
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::{doc, XML};
    use scene::glam::Vec3;

    #[test]
    fn one_undo_step_per_drag() {
        let mut map = doc(XML);
        let a = map.find_by_name("a").unwrap();
        let mut t = map.local_transform(a);
        let start = DragEvents { started: true, changed: true, stopped: false };
        let mid = DragEvents { changed: true, ..Default::default() };
        let stop = DragEvents { stopped: true, ..Default::default() };
        t.translation.x = 1.0;
        apply_transform_edit(&mut map, a, t, start);
        for x in 2..10 {
            t.translation.x = x as f32;
            apply_transform_edit(&mut map, a, t, mid);
        }
        apply_transform_edit(&mut map, a, t, stop);
        assert_eq!(map.local_transform(a).translation, Vec3::new(9.0, 0.0, 0.0));
        // Tastatureingabe: eigener Schritt
        t.rotation_deg.y = 45.0;
        apply_transform_edit(&mut map, a, t, mid);
        assert!(map.undo());
        assert_eq!(map.local_transform(a).rotation_deg.y, 0.0);
        assert_eq!(map.undo_label(), Some("Transformieren"));
        assert!(map.undo());
        assert_eq!(map.local_transform(a).translation, Vec3::ZERO, "ganzer Drag in einem Schritt");
        assert!(!map.can_undo());
        assert!(!map.is_modified());
    }

    #[test]
    fn xml_names() {
        assert!(is_xml_name("clipDistance"));
        assert!(is_xml_name("_a-b.c"));
        assert!(!is_xml_name("1a"));
        assert!(!is_xml_name("a b"));
        assert!(!is_xml_name(""));
    }
}
