//! Scenegraph: Baumansicht des [`MapDocument`] mit virtuellem Scrollen (nur sichtbare Zeilen werden
//! gezeichnet), Lazy-Aufklappen, Suche, Mehrfachauswahl, Sichtbarkeit, Umbenennen, Löschen, Drag&Drop.

use std::collections::HashSet;

use eframe::egui::{self, Align2, FontId, RichText, Sense, Stroke};
use egui_phosphor::regular as icons;
use scene::{ChangeSet, MapDocument, NodeId};

use crate::actions::{self, DropTarget};
use crate::scene_model::kind_icon;
use crate::theme::Theme;

/// Eine sichtbare Zeile des Baums.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub node: NodeId,
    pub depth: u32,
    pub has_children: bool,
}

/// Flacht den Baum ab: Wurzeln + Kinder aufgeklappter Nodes (Pre-Order). Aufwand ∝ sichtbare Zeilen.
pub fn flatten(map: &MapDocument, expanded: &HashSet<NodeId>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, u32)> = map.roots().into_iter().rev().map(|n| (n, 0)).collect();
    while let Some((n, depth)) = stack.pop() {
        let has_children = map.subtree(n).len() > 1;
        out.push(Row { node: n, depth, has_children });
        if has_children && expanded.contains(&n) {
            for c in map.children(n).into_iter().rev() {
                stack.push((c, depth + 1));
            }
        }
    }
    out
}

/// Alle Nodes, deren Name `needle` enthält (ohne Groß-/Kleinschreibung), in Pre-Order.
pub fn search(map: &MapDocument, needle: &str) -> Vec<NodeId> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let d = map.document();
    map.nodes()
        .iter()
        .copied()
        .filter(|&n| d.get_raw(n, "name").is_some_and(|v| v.to_lowercase().contains(&needle)))
        .collect()
}

/// Pfad `a / b / c` eines Nodes.
pub fn node_path(map: &MapDocument, node: NodeId) -> String {
    let mut parts = vec![map.name(node)];
    let mut p = map.parent(node);
    while let Some(q) = p {
        parts.push(map.name(q));
        p = map.parent(q);
    }
    parts.reverse();
    parts.join(" / ")
}

/// Nach dem Zeichnen auszuführende Änderung (Dokument ist während des Zeichnens nur geliehen).
type Pending = Box<dyn FnOnce(&mut MapDocument, &mut ScenegraphState)>;

/// Drag&Drop-Nutzlast.
#[derive(Clone, Debug)]
struct DragNodes(Vec<NodeId>);

#[derive(Default)]
pub struct ScenegraphState {
    pub search: String,
    expanded: HashSet<NodeId>,
    rows: Vec<Row>,
    rows_valid: bool,
    hits: Vec<NodeId>,
    hits_for: Option<String>,
    anchor: Option<NodeId>,
    /// (Node, Text, Fokus schon gesetzt)
    renaming: Option<(NodeId, String, bool)>,
    last_primary: Option<NodeId>,
    scroll_to: Option<usize>,
    /// Von außen (F2): Umbenennen des primär ausgewählten Nodes starten.
    pub request_rename: bool,
    /// Vom Kontextmenü: Auswahl fokussieren (die App bewegt die Kamera).
    pub request_focus: bool,
}

impl ScenegraphState {
    /// Nach Dokumentänderungen aufrufen.
    pub fn on_changes(&mut self, map: &MapDocument, c: &ChangeSet) {
        if c.structure_changed {
            self.rows_valid = false;
            self.expanded.retain(|&n| map.is_node(n));
        }
        if c.structure_changed || !c.attributes_changed.is_empty() {
            self.hits_for = None;
        }
    }

    /// Neues Dokument.
    pub fn reset(&mut self) {
        *self = ScenegraphState { search: std::mem::take(&mut self.search), ..Default::default() };
    }

    pub fn rows(&mut self, map: &MapDocument) -> &[Row] {
        if !self.rows_valid {
            self.rows = flatten(map, &self.expanded);
            self.rows_valid = true;
        }
        &self.rows
    }

    pub fn set_expanded(&mut self, node: NodeId, open: bool) {
        let changed = if open { self.expanded.insert(node) } else { self.expanded.remove(&node) };
        self.rows_valid &= !changed;
    }

    /// Vorfahren aufklappen und zur Zeile scrollen.
    pub fn reveal(&mut self, map: &MapDocument, node: NodeId) {
        let mut p = map.parent(node);
        while let Some(q) = p {
            self.set_expanded(q, true);
            p = map.parent(q);
        }
        let rows = self.rows(map);
        self.scroll_to = rows.iter().position(|r| r.node == node);
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut ScenegraphState, map: Option<&mut MapDocument>, theme: &Theme) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(icons::MAGNIFYING_GLASS).weak());
        let clear = ui.spacing().interact_size.y;
        let w = ui.available_width() - clear - ui.spacing().item_spacing.x;
        ui.add_sized([w.max(0.0), clear], egui::TextEdit::singleline(&mut st.search).hint_text("Knoten suchen"));
        if ui.add_enabled(!st.search.is_empty(), egui::Button::new(icons::X).frame(false)).on_hover_text("Suche leeren").clicked() {
            st.search.clear();
        }
    });
    let Some(map) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine Map geladen").weak());
        return;
    };
    // Auswahl von außen (Viewport) → aufklappen + hinscrollen
    let primary = map.selection.primary();
    if primary != st.last_primary {
        if let Some(p) = primary.filter(|&p| map.is_node(p)) {
            st.reveal(map, p);
        }
        st.last_primary = primary;
    }
    if std::mem::take(&mut st.request_rename) {
        if let Some(p) = primary {
            st.renaming = Some((p, map.name(p), false));
            st.reveal(map, p);
        }
    }

    let searching = !st.search.trim().is_empty();
    if searching && st.hits_for.as_deref() != Some(st.search.as_str()) {
        st.hits = search(map, &st.search);
        st.hits_for = Some(st.search.clone());
    }
    let info = if searching {
        format!("{} Treffer · {} Knoten", st.hits.len(), map.node_count())
    } else {
        format!("{} Knoten · {} ausgewählt", map.node_count(), map.selection.len())
    };
    ui.label(RichText::new(info).small().color(theme.text_weak.c()));
    ui.separator();

    let row_h = ui.spacing().interact_size.y;
    let list: Vec<Row> = if searching {
        st.hits.iter().map(|&node| Row { node, depth: 0, has_children: false }).collect()
    } else {
        st.rows(map).to_vec()
    };
    let order: Vec<NodeId> = list.iter().map(|r| r.node).collect();
    let mut area = egui::ScrollArea::vertical().id_salt("scenegraph").auto_shrink([false, false]);
    if let Some(i) = st.scroll_to.take() {
        if !searching {
            let view_h = ui.available_height();
            let spacing = ui.spacing().item_spacing.y;
            area = area.vertical_scroll_offset(((i as f32) * (row_h + spacing) - view_h * 0.5).max(0.0));
        }
    }
    let mut pending: Vec<Pending> = Vec::new();
    area.show_rows(ui, row_h, list.len(), |ui, range| {
        for row in &list[range] {
            row_ui(ui, st, map, row, &order, searching, row_h, theme, &mut pending);
        }
        // Leerfläche unter dem Baum: Drop = oberste Ebene
        let rest = ui.available_rect_before_wrap();
        if rest.height() > 4.0 {
            let r = ui.allocate_rect(rest, Sense::hover());
            if let Some(p) = r.dnd_release_payload::<DragNodes>() {
                let nodes = p.0.clone();
                pending.push(Box::new(move |m, _| run(actions::move_nodes(m, &nodes, DropTarget::Into(None)))));
            }
        }
    });
    for f in pending {
        f(map, st);
    }
}

fn run<T>(r: Result<T, scene::SceneError>) {
    if let Err(e) = r {
        tracing::error!("{e}");
    }
}

#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &mut egui::Ui,
    st: &mut ScenegraphState,
    map: &MapDocument,
    row: &Row,
    order: &[NodeId],
    searching: bool,
    row_h: f32,
    theme: &Theme,
    pending: &mut Vec<Pending>,
) {
    let n = row.node;
    if !map.is_node(n) {
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::hover());
        return;
    }
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, row_h), Sense::click_and_drag());
    let indent = 14.0;
    let x0 = rect.left() + 2.0 + row.depth as f32 * indent;
    let exp_rect = egui::Rect::from_min_size(egui::pos2(x0, rect.top()), egui::vec2(indent, row_h));
    let eye_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - row_h - 2.0, rect.top()), egui::vec2(row_h, row_h));
    let exp = (row.has_children && !searching).then(|| ui.interact(exp_rect, ui.id().with(("exp", n)), Sense::click()));
    let eye = ui.interact(eye_rect, ui.id().with(("eye", n)), Sense::click());

    let selected = map.selection.contains(n);
    let painter = ui.painter();
    let row_radius = theme.compact_radius();
    if selected {
        let primary = map.selection.primary() == Some(n);
        let base = if primary { theme.widget } else { theme.bg_panel };
        painter.rect_filled(rect, row_radius, theme.selection_fill(base));
        if primary {
            let marker = egui::Rect::from_center_size(rect.left_center() + egui::vec2(2.0, 0.0), egui::vec2(2.0, row_h - 8.0));
            painter.rect_filled(marker, 1, theme.accent.c());
        }
    } else if resp.hovered() {
        painter.rect_filled(rect, row_radius, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    // Drop-Ziel-Anzeige
    let mut drop_before = false;
    if let Some(p) = resp.dnd_hover_payload::<DragNodes>() {
        if !p.0.contains(&n) {
            let y = ui.ctx().pointer_hover_pos().map_or(rect.center().y, |p| p.y);
            drop_before = y < rect.top() + rect.height() * 0.3;
            let stroke = Stroke::new(2.0, theme.accent.c());
            if drop_before {
                painter.hline(rect.x_range(), rect.top(), stroke);
            } else {
                painter.rect_stroke(rect, row_radius, stroke, egui::StrokeKind::Inside);
            }
        }
    }
    let text_color = if !map.is_visible(n) {
        theme.text_weak.c()
    } else if selected {
        theme.text_strong.c()
    } else {
        theme.text.c()
    };
    let font = FontId::proportional(theme.font_size);
    if let Some(e) = &exp {
        let open = st.expanded.contains(&n);
        let arrow = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
        let c = if e.hovered() { ui.visuals().strong_text_color() } else { theme.text_weak.c() };
        painter.text(exp_rect.center(), Align2::CENTER_CENTER, arrow, font.clone(), c);
    }
    let icon_x = x0 + indent + 2.0;
    painter.text(egui::pos2(icon_x, rect.center().y), Align2::LEFT_CENTER, kind_icon(map.kind(n)), font.clone(), text_color);
    let name_x = icon_x + theme.font_size + 6.0;
    let eye_icon = if map.own_visibility(n) { icons::EYE } else { icons::EYE_SLASH };
    let eye_color = if eye.hovered() { ui.visuals().strong_text_color() } else { theme.text_weak.c() };
    painter.text(eye_rect.center(), Align2::CENTER_CENTER, eye_icon, font.clone(), eye_color);

    let renaming = st.renaming.as_ref().is_some_and(|r| r.0 == n);
    if renaming {
        let edit_rect = egui::Rect::from_min_max(egui::pos2(name_x - 2.0, rect.top()), egui::pos2(eye_rect.left() - 4.0, rect.bottom()));
        let (_, text, focused) = st.renaming.as_mut().expect("renaming");
        let r = ui.put(edit_rect, egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(2, 0)));
        if !*focused {
            r.request_focus();
            *focused = true;
        }
        let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if esc {
            st.renaming = None;
        } else if r.lost_focus() || enter {
            let name = text.clone();
            st.renaming = None;
            pending.push(Box::new(move |m, _| run(actions::rename(m, n, &name))));
        }
    } else {
        let name = map.name(n);
        let label = if name.is_empty() { format!("<{}>", map.tag(n)) } else { name };
        let galley = painter.layout_no_wrap(label, font, text_color);
        let clip = egui::Rect::from_min_max(rect.min, egui::pos2(eye_rect.left() - 2.0, rect.bottom()));
        ui.painter().with_clip_rect(clip).galley(egui::pos2(name_x, rect.center().y - galley.size().y * 0.5), galley, text_color);
    }

    // ---- Interaktion
    if let Some(e) = exp {
        if e.clicked() {
            let open = !st.expanded.contains(&n);
            // Alt+Klick klappt den ganzen Teilbaum (nur Nodes mit Kindern)
            if ui.input(|i| i.modifiers.alt) {
                for &s in map.subtree(n) {
                    if map.subtree(s).len() > 1 {
                        st.set_expanded(s, open);
                    }
                }
            } else {
                st.set_expanded(n, open);
            }
            return;
        }
    }
    if eye.clicked() {
        pending.push(Box::new(move |m, _| run(actions::toggle_visibility(m, n))));
        return;
    }
    if resp.double_clicked() {
        st.renaming = Some((n, map.name(n), false));
    } else if resp.clicked() {
        let m = ui.input(|i| i.modifiers);
        let order = order.to_vec();
        let anchor = st.anchor;
        if !m.shift {
            st.anchor = Some(n);
        }
        pending.push(Box::new(move |map, st| {
            actions::click_select(map, &order, n, m.command, m.shift, anchor);
            st.last_primary = map.selection.primary();
        }));
    }
    if resp.drag_started() {
        let nodes = if selected { map.selection.nodes().to_vec() } else { vec![n] };
        resp.dnd_set_drag_payload(DragNodes(nodes));
    }
    if let Some(p) = resp.dnd_release_payload::<DragNodes>() {
        let nodes = p.0.clone();
        if !nodes.contains(&n) {
            let target = if drop_before { DropTarget::Before(n) } else { DropTarget::Into(Some(n)) };
            pending.push(Box::new(move |m, st| {
                run(actions::move_nodes(m, &nodes, target));
                if let DropTarget::Into(Some(p)) = target {
                    st.set_expanded(p, true);
                }
            }));
        }
    }
    if searching && resp.hovered() {
        resp.clone().on_hover_text(node_path(map, n));
    }
    resp.context_menu(|ui| {
        if !map.selection.contains(n) {
            pending.push(Box::new(move |m, _| m.selection.set([n])));
        }
        if ui.button(format!("{} Umbenennen\tF2", icons::PENCIL_SIMPLE)).clicked() {
            st.renaming = Some((n, map.name(n), false));
            ui.close();
        }
        let vis = if map.own_visibility(n) { "Ausblenden" } else { "Einblenden" };
        if ui.button(format!("{} {vis}", icons::EYE)).clicked() {
            pending.push(Box::new(move |m, _| run(actions::toggle_visibility(m, n))));
            ui.close();
        }
        if ui.button(format!("{} Fokussieren\tF", icons::CROSSHAIR)).clicked() {
            st.request_focus = true;
            ui.close();
        }
        if row.has_children && ui.button(format!("{} Alles aufklappen", icons::CARET_DOUBLE_DOWN)).clicked() {
            for &s in map.subtree(n) {
                if map.subtree(s).len() > 1 {
                    st.set_expanded(s, true);
                }
            }
            ui.close();
        }
        ui.separator();
        if ui.button(format!("{} Löschen\tEntf", icons::TRASH)).clicked() {
            pending.push(Box::new(move |m, _| {
                if !m.selection.contains(n) {
                    m.selection.set([n]);
                }
                run(actions::delete_selection(m));
            }));
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::{doc, XML};

    fn names(map: &MapDocument, rows: &[Row]) -> Vec<String> {
        rows.iter().map(|r| format!("{}{}", "-".repeat(r.depth as usize), map.name(r.node))).collect()
    }

    #[test]
    fn flatten_shows_only_expanded_children() {
        let map = doc(XML);
        let mut exp = HashSet::new();
        let rows = flatten(&map, &exp);
        assert_eq!(names(&map, &rows), ["root", "terrain"]);
        assert!(rows[0].has_children && !rows[1].has_children);
        exp.insert(map.find_by_name("root").unwrap());
        assert_eq!(names(&map, &flatten(&map, &exp)), ["root", "-a", "-lod", "-col", "-unknownMesh", "terrain"]);
        exp.insert(map.find_by_name("lod").unwrap());
        let rows = flatten(&map, &exp);
        assert_eq!(rows.len(), 8);
        assert_eq!(names(&map, &rows)[3], "--LOD0");
    }

    #[test]
    fn reveal_expands_ancestors_and_scrolls() {
        let map = doc(XML);
        let mut st = ScenegraphState::default();
        let l1 = map.find_by_name("LOD1").unwrap();
        st.reveal(&map, l1);
        assert_eq!(st.scroll_to, Some(4));
        assert_eq!(st.rows(&map)[4].node, l1);
    }

    #[test]
    fn search_and_path() {
        let map = doc(XML);
        let hits = search(&map, "lod");
        assert_eq!(hits.len(), 3);
        assert_eq!(node_path(&map, hits[1]), "root / lod / LOD0");
        assert!(search(&map, "  ").is_empty());
    }

    #[test]
    fn structure_changes_invalidate_rows() {
        let mut map = doc(XML);
        let mut st = ScenegraphState::default();
        let root = map.find_by_name("root").unwrap();
        st.set_expanded(root, true);
        assert_eq!(st.rows(&map).len(), 6);
        map.execute(scene::Command::DeleteNode { node: map.find_by_name("a").unwrap() }).unwrap();
        let c = map.take_changes();
        st.on_changes(&map, &c);
        assert_eq!(st.rows(&map).len(), 5);
        map.undo();
        let c = map.take_changes();
        st.on_changes(&map, &c);
        assert_eq!(st.rows(&map).len(), 6);
    }

    /// 163k Nodes: Abflachen mit allem aufgeklappt und Suche bleiben schnell genug für die UI.
    #[test]
    fn flatten_map_us_is_fast() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
        if !path.exists() {
            return;
        }
        let map = MapDocument::open_with(&path, scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let all: HashSet<NodeId> = map.nodes().iter().copied().collect();
        let t = std::time::Instant::now();
        let rows = flatten(&map, &all);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        assert_eq!(rows.len(), map.node_count());
        let t = std::time::Instant::now();
        let hits = search(&map, "lod");
        let sms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!("flatten {} rows: {ms:.1} ms, search {} hits: {sms:.1} ms", rows.len(), hits.len());
        assert!(ms < 1000.0 && sms < 1000.0);
    }
}
