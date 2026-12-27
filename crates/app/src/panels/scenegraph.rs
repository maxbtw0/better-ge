//! Scenegraph: Baumansicht des [`MapDocument`] mit virtuellem Scrollen (nur sichtbare Zeilen werden
//! gezeichnet), Lazy-Aufklappen, Suche, Mehrfachauswahl, Sichtbarkeit, Umbenennen, Löschen, Drag&Drop.

use std::{collections::HashSet, sync::Arc};

use eframe::egui::{self, Align2, FontId, RichText, Sense, Stroke};
use egui_phosphor::regular as icons;
use rayon::prelude::*;
use scene::attribute_transfer::Group;
use scene::{ChangeSet, MapDocument, NodeId, NodeKind};

use crate::actions::{self, DropTarget};
use crate::keybinds::{Gesture, Keybinds};
use crate::panels::ObjectEdit;
use crate::scene_model::kind_icon;
use crate::theme::Theme;

/// Eine sichtbare Zeile des Baums.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub node: NodeId,
    pub depth: u32,
    pub has_children: bool,
    preview: Option<(usize, usize, egui::Id)>,
}

/// Flacht den Baum ab: Wurzeln + Kinder aufgeklappter Nodes (Pre-Order). Aufwand ∝ sichtbare Zeilen.
pub fn flatten(map: &MapDocument, expanded: &HashSet<NodeId>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, u32)> = map.roots().into_iter().rev().map(|n| (n, 0)).collect();
    while let Some((n, depth)) = stack.pop() {
        let has_children = map.subtree(n).len() > 1 || map.kind(n) == NodeKind::ReferenceNode;
        out.push(Row { node: n, depth, has_children, preview: None });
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
    map.nodes().par_iter().copied().filter(|&n| d.get(n, "name").is_some_and(|v| v.to_lowercase().contains(&needle))).collect()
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
    search: String,
    expanded: HashSet<NodeId>,
    rows: Arc<[Row]>,
    order: Arc<[NodeId]>,
    rows_valid: bool,
    tree_revision: u64,
    preview_dirty: bool,
    preview_expanded: HashSet<(NodeId, egui::Id)>,
    preview_all: HashSet<NodeId>,
    hits: Arc<[NodeId]>,
    hits_for: Option<String>,
    anchor: Option<NodeId>,
    /// (Node, Text, Fokus schon gesetzt)
    renaming: Option<(NodeId, String, bool)>,
    last_primary: Option<NodeId>,
    scroll_to: Option<usize>,
    /// Von außen (F2): Umbenennen des primär ausgewählten Nodes starten.
    pub request_rename: bool,
    /// Es liegen kopierte Objekte bereit (für „Einfügen“ im Rechtsklickmenü).
    pub can_paste: bool,
    /// Vom Kontextmenü: Auswahl fokussieren (die App bewegt die Kamera).
    pub request_focus: bool,
    /// Im Rechtsklickmenü gewählt, führt die App aus.
    pub request: Option<Request>,
    bones: crate::scene_model::BoneCache,
}

/// Wunsch aus dem Rechtsklickmenü, der ein Fenster oder einen Modus der App öffnet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// Duplizieren, Kopieren oder Einfügen wie im Menü „Bearbeiten“.
    Edit(ObjectEdit),
    /// „Freeze Transformations“ für die Auswahl.
    Freeze,
    CopyMaterial(NodeId),
    /// Fenster „Attribute übertragen“ mit diesem Objekt als Quelle.
    TransferAttributes(NodeId),
}

impl ScenegraphState {
    /// Nach Dokumentänderungen aufrufen.
    pub fn on_changes(&mut self, map: &MapDocument, c: &ChangeSet) {
        if c.structure_changed || c.files_changed {
            self.rows_valid = false;
            self.expanded.retain(|&n| map.is_node(n));
            self.preview_expanded.retain(|(n, _)| map.is_node(*n));
            self.preview_all.retain(|n| map.is_node(*n));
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
            self.rows = flatten(map, &self.expanded).into();
            self.order = self.rows.iter().map(|r| r.node).collect();
            self.rows_valid = true;
            self.preview_dirty = true;
        }
        &self.rows
    }

    // Preview rows have no independent document IDs. Every click goes to the owning
    // ReferenceNode, and range selection continues to use the editable row order.
    fn update_previews(&mut self, map: &MapDocument, refs: &crate::references::RefLibrary) {
        if self.tree_revision != refs.tree_revision {
            self.tree_revision = refs.tree_revision;
            if self.expanded.iter().any(|&n| map.kind(n) == NodeKind::ReferenceNode) {
                self.rows_valid = false;
            }
        }
        self.rows(map);
        if !std::mem::take(&mut self.preview_dirty) {
            return;
        }
        let mut rows = Vec::new();
        for row in self.rows.iter().copied() {
            rows.push(row);
            if !self.expanded.contains(&row.node) || map.kind(row.node) != NodeKind::ReferenceNode {
                continue;
            }
            let Some(i) = refs.node_file(map, row.node) else { continue };
            self.append_preview(refs, i, row, &mut Vec::new(), &mut rows);
        }
        self.rows = rows.into();
        if let Some(n) = map.selection.primary().filter(|_| self.scroll_to.is_some()) {
            self.scroll_to = self.rows.iter().position(|r| r.node == n);
        }
    }

    fn append_preview(&self, refs: &crate::references::RefLibrary, file: usize, parent: Row, stack: &mut Vec<usize>, rows: &mut Vec<Row>) {
        let Some(data) = refs.loaded(file) else { return };
        let branch = parent.preview.map_or_else(|| egui::Id::new(parent.node), |(_, _, id)| id);
        stack.push(file);
        let mut hidden_below = None;
        for (index, node) in data.tree.iter().enumerate() {
            if hidden_below.is_some_and(|depth| node.depth > depth) {
                continue;
            }
            let nested = node.nested.as_deref().and_then(|path| refs.file_index(path)).filter(|n| !stack.contains(n));
            let has_children = nested.is_some() || data.tree.get(index + 1).is_some_and(|next| next.depth > node.depth);
            let id = branch.with((file, index));
            let row = Row { node: parent.node, depth: parent.depth + 1 + node.depth, has_children, preview: Some((file, index, id)) };
            rows.push(row);
            let open = self.preview_open((parent.node, id));
            hidden_below = (!open && has_children).then_some(node.depth);
            if let Some(next) = nested.filter(|_| open) {
                self.append_preview(refs, next, row, stack, rows);
            }
        }
        stack.pop();
    }

    fn preview_open(&self, key: (NodeId, egui::Id)) -> bool {
        self.preview_all.contains(&key.0) ^ self.preview_expanded.contains(&key)
    }

    fn set_subtree_expanded(&mut self, map: &MapDocument, node: NodeId, open: bool) {
        for &s in map.subtree(node) {
            if map.kind(s) == NodeKind::ReferenceNode {
                self.preview_expanded.retain(|(root, _)| *root != s);
                if open {
                    self.preview_all.insert(s);
                } else {
                    self.preview_all.remove(&s);
                }
                self.rows_valid = false;
            }
            if map.subtree(s).len() > 1 || map.kind(s) == NodeKind::ReferenceNode {
                self.set_expanded(s, open);
            }
        }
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
        self.scroll_to = self.rows(map).iter().position(|r| r.node == node);
        if self.scroll_to.is_none() && map.is_node(node) {
            self.rows_valid = false;
            self.scroll_to = self.rows(map).iter().position(|r| r.node == node);
        }
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut ScenegraphState, map: Option<(&mut MapDocument, &crate::references::RefLibrary)>, theme: &Theme, keys: &Keybinds) {
    let Some((map, refs)) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new(t!("No I3D loaded")).weak());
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
        if let Some(p) = primary.filter(|&n| map.kind(n) != NodeKind::ReferenceNode) {
            st.renaming = Some((p, map.name(p), false));
            st.search.clear();
            st.reveal(map, p);
        }
    }
    let row_h = ui.spacing().interact_size.y;
    let mut pending = Vec::new();
    search_ui(ui, st, map, row_h, theme, &mut pending, keys);
    for edit in pending.drain(..) {
        edit(map, st);
    }
    ui.label(RichText::new(t!("{} nodes · {} selected", map.node_count(), map.selection.len())).small().color(theme.text_weak.c()));
    ui.separator();

    st.update_previews(map, refs);
    let list = st.rows.clone();
    let order = st.order.clone();
    let mut area = egui::ScrollArea::vertical().id_salt("scenegraph").auto_shrink([false, false]);
    if let Some(i) = st.scroll_to.take() {
        let view_h = ui.available_height();
        let spacing = ui.spacing().item_spacing.y;
        area = area.vertical_scroll_offset(((i as f32) * (row_h + spacing) - view_h * 0.5).max(0.0));
    }
    area.show_rows(ui, row_h, list.len(), |ui, range| {
        for i in range {
            let preview = list[i].preview.and_then(|(file, index, _)| refs.loaded(file)?.tree.get(index));
            let next = list.get(i + 1).filter(|r| r.preview.is_none());
            row_ui(ui, st, map, &list[i], preview, next, &order, false, row_h, theme, &mut pending, keys);
        }
        if egui::DragAndDrop::has_payload_of_type::<DragNodes>(ui.ctx()) {
            scroll_during_drag(ui);
        }
    });
    drag_preview(ui, map, theme);
    for f in pending {
        f(map, st);
    }
}

fn search_ui(ui: &mut egui::Ui, st: &mut ScenegraphState, map: &MapDocument, row_h: f32, theme: &Theme, pending: &mut Vec<Pending>, keys: &Keybinds) {
    let field = egui::TextEdit::singleline(&mut st.search).hint_text(t!("{} Search", icons::MAGNIFYING_GLASS));
    let edit = ui.add_sized([ui.available_width(), row_h], field);
    if !st.search.is_empty() {
        // Liegt im Feld, damit sich dessen Breite beim Tippen nicht ändert
        let x = egui::Rect::from_min_max(egui::pos2(edit.rect.right() - row_h, edit.rect.top()), edit.rect.max);
        if ui.put(x, egui::Button::new(icons::X).frame(false)).on_hover_text(t!("Clear search")).clicked() {
            st.search.clear();
            edit.request_focus();
        }
    }
    if (edit.has_focus() || edit.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.search.clear();
        edit.surrender_focus();
        return;
    }
    if st.search.trim().is_empty() {
        return;
    }
    if st.hits_for.as_deref() != Some(st.search.as_str()) {
        st.hits = search(map, &st.search).into();
        st.hits_for = Some(st.search.clone());
    }
    if st.hits.is_empty() {
        ui.label(RichText::new(t!("No matching nodes")).weak());
        return;
    }
    ui.label(RichText::new(t!("{} matches", st.hits.len())).small().weak());
    if (edit.has_focus() || edit.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let node = st.hits[0];
        pending.push(Box::new(move |map, st| {
            map.selection.set([node]);
            st.search.clear();
            st.reveal(map, node);
        }));
        return;
    }
    let order = st.hits.clone();
    let height = (ui.available_height() * 0.4).clamp(row_h, 240.0);
    egui::ScrollArea::vertical().id_salt("scenegraph-search").auto_shrink([false, true]).max_height(height).show_rows(ui, row_h, order.len(), |ui, range| {
        for &node in &order[range] {
            let row = Row { node, depth: 0, has_children: false, preview: None };
            row_ui(ui, st, map, &row, None, None, &order, true, row_h, theme, pending, keys);
        }
    });
    ui.separator();
}

fn scroll_during_drag(ui: &mut egui::Ui) {
    let bounds = ui.clip_rect();
    let Some(pos) = ui.ctx().pointer_hover_pos().filter(|&p| bounds.contains(p)) else { return };
    let dt = ui.input(|i| if i.pointer.primary_down() { i.stable_dt } else { 0.0 });
    let edge = (bounds.height() / 4.0).min(28.0);
    let direction = (bounds.top() + edge - pos.y).max(0.0) - (pos.y - bounds.bottom() + edge).max(0.0);
    if direction != 0.0 && dt > 0.0 {
        ui.scroll_with_delta_animation(egui::vec2(0.0, direction * 24.0 * dt), egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

fn drag_preview(ui: &egui::Ui, map: &MapDocument, theme: &Theme) {
    let Some(nodes) = egui::DragAndDrop::payload::<DragNodes>(ui.ctx()) else { return };
    let Some(pos) = ui.ctx().pointer_hover_pos() else { return };
    let Some(&node) = nodes.0.first().filter(|&&n| map.is_node(n)) else { return };
    if !ui.input(|i| i.pointer.primary_down()) {
        return;
    }
    let label = if nodes.0.len() == 1 { map.name(node) } else { t!("{} objects", nodes.0.len()) };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.id().with("drag-preview")));
    let text = painter.layout_no_wrap(format!("{}  {label}", kind_icon(map.kind(node))), FontId::proportional(theme.font_size), theme.text_strong.c());
    let padded = text.size() + egui::vec2(16.0, 10.0);
    let screen = ui.ctx().content_rect();
    let x = (pos.x + 14.0).min(screen.right() - padded.x).max(screen.left());
    let y = if pos.y + 16.0 + padded.y <= screen.bottom() { pos.y + 16.0 } else { pos.y - padded.y - 8.0 };
    let rect = egui::Rect::from_min_size(egui::pos2(x, y), padded);
    painter.rect(rect, theme.compact_radius(), theme.bg_panel.c(), Stroke::new(1.0, theme.accent.c()), egui::StrokeKind::Inside);
    painter.galley(rect.min + egui::vec2(8.0, 5.0), text, theme.text_strong.c());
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
    preview: Option<&crate::references::RefTreeNode>,
    next: Option<&Row>,
    order: &Arc<[NodeId]>,
    searching: bool,
    row_h: f32,
    theme: &Theme,
    pending: &mut Vec<Pending>,
    keys: &Keybinds,
) {
    let n = row.node;
    if !map.is_node(n) {
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::hover());
        return;
    }
    let width = ui.available_width();
    let (_, rect) = ui.allocate_space(egui::vec2(width, row_h));
    let key = row.preview.map(|(_, _, id)| (n, id));
    // A hit and its tree row may be visible at the same time.
    let id = key.map_or_else(|| ui.id().with(("scene-node", searching, n)), |k| ui.id().with(("reference-child", k)));
    let resp = ui.interact(rect, id, if preview.is_some() { Sense::click() } else { Sense::click_and_drag() });
    let indent = 14.0;
    let x0 = rect.left() + 2.0 + row.depth as f32 * indent;
    let exp_rect = egui::Rect::from_min_size(egui::pos2(x0, rect.top()), egui::vec2(indent, row_h));
    let eye_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - row_h - 2.0, rect.top()), egui::vec2(row_h, row_h));
    let exp = (row.has_children && !searching).then(|| ui.interact(exp_rect, id.with("exp"), Sense::click()));
    let eye = ui.interact(eye_rect, id.with("eye"), if preview.is_some() || map.kind(n) == NodeKind::ReferenceNode { Sense::hover() } else { Sense::click() });

    let selected = preview.is_none() && map.selection.contains(n);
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
    let gap = if searching { 0.0 } else { ui.spacing().item_spacing.y * 0.5 };
    let hit = rect.expand2(egui::vec2(0.0, gap));
    let drop_target = egui::DragAndDrop::payload::<DragNodes>(ui.ctx()).and_then(|nodes| {
        if preview.is_some() { return None; }
        let pos = ui.ctx().pointer_hover_pos()?;
        // Keep the midpoint of a gap in exactly one row's hit area.
        if pos.y >= hit.bottom() || !ui.rect_contains_pointer(hit) {
            return None;
        }
        let edge = row_h * 0.2;
        let (target, line) = if searching {
            (DropTarget::Into(Some(n)), None)
        } else if pos.y < rect.top() + edge {
            (DropTarget::Before(n), Some((x0, hit.top())))
        } else if pos.y > rect.bottom() - edge {
            let (target, depth) = next.map_or((DropTarget::After(n), row.depth), |next| (DropTarget::Before(next.node), next.depth));
            (target, Some((rect.left() + 2.0 + depth as f32 * indent, hit.bottom())))
        } else {
            (DropTarget::Into(Some(n)), None)
        };
        actions::can_drop(map, &nodes.0, target).then_some((target, line, nodes))
    });
    if let Some((_, line, _)) = &drop_target {
        let stroke = Stroke::new(2.0, theme.accent.c());
        if let Some((left, y)) = line {
            painter.hline((*left).min(rect.right() - 3.0)..=rect.right(), *y, stroke);
            painter.circle_filled(egui::pos2((*left).min(rect.right() - 3.0), *y), 2.5, theme.accent.c());
        } else {
            painter.rect_stroke(rect, row_radius, stroke, egui::StrokeKind::Inside);
        }
    }
    let text_color = if !map.is_visible(n) || preview.is_some_and(|p| !p.visible) {
        theme.text_weak.c()
    } else if selected {
        theme.text_strong.c()
    } else {
        theme.text.c()
    };
    let font = FontId::proportional(theme.font_size);
    let open = key.map_or_else(|| st.expanded.contains(&n), |k| st.preview_open(k));
    if let Some(e) = &exp {
        let arrow = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
        let c = if e.hovered() { ui.visuals().strong_text_color() } else { theme.text_weak.c() };
        painter.text(exp_rect.center(), Align2::CENTER_CENTER, arrow, font.clone(), c);
    }
    let icon_x = x0 + indent + 2.0;
    let kind = preview.map_or_else(|| map.kind(n), |p| p.kind);
    let bone = kind == NodeKind::TransformGroup && preview.map_or_else(|| st.bones.get(map).contains(&n), |p| p.bone);
    let icon_size = if kind == NodeKind::TransformGroup && !bone { theme.font_size + 5.0 } else { theme.font_size };
    let icon = crate::scene_model::node_icon(kind, bone);
    painter.text(egui::pos2(icon_x, rect.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(icon_size), text_color);
    let name_x = icon_x + theme.font_size + 9.0;
    let locked = preview.is_some() || kind == NodeKind::ReferenceNode;
    let eye_icon = if locked {
        icons::LOCK_SIMPLE
    } else if map.own_visibility(n) {
        icons::EYE
    } else {
        icons::EYE_SLASH
    };
    let eye_color = if !locked && eye.hovered() { ui.visuals().strong_text_color() } else { theme.text_weak.c() };
    painter.text(eye_rect.center(), Align2::CENTER_CENTER, eye_icon, font.clone(), eye_color);

    let renaming = !locked && st.renaming.as_ref().is_some_and(|r| r.0 == n);
    if renaming {
        let edit_rect = egui::Rect::from_min_max(egui::pos2(name_x - 2.0, rect.top()), egui::pos2(eye_rect.left() - 4.0, rect.bottom()));
        let (_, text, focused) = st.renaming.as_mut().expect("renaming");
        let r = ui.put(edit_rect, egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(2, 0)));
        if !*focused {
            r.request_focus();
            *focused = true;
            // Alles markiert: Tippen ersetzt den alten Namen
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), r.id).unwrap_or_default();
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), r.id);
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
        let name = preview.map_or_else(|| map.name(n), |p| p.name.clone());
        let label = if searching {
            map.parent(n).map_or_else(|| name.clone(), |parent| format!("{name}  ·  {}", node_path(map, parent)))
        } else if name.is_empty() {
            format!("<{}>", map.tag(n))
        } else {
            name
        };
        let galley = painter.layout_no_wrap(label, font, text_color);
        let clip = egui::Rect::from_min_max(rect.min, egui::pos2(eye_rect.left() - 2.0, rect.bottom()));
        ui.painter().with_clip_rect(clip).galley(egui::pos2(name_x, rect.center().y - galley.size().y * 0.5), galley, text_color);
    }

    // ---- Interaktion
    if let Some(e) = exp {
        if e.clicked() {
            if let Some(k) = key {
                if !st.preview_expanded.remove(&k) {
                    st.preview_expanded.insert(k);
                }
                st.rows_valid = false;
                return;
            }
            let open = !open;
            if ui.input(|i| keys.held(Gesture::ToggleSubtree, i.modifiers)) {
                st.set_subtree_expanded(map, n, open);
            } else {
                st.set_expanded(n, open);
            }
            return;
        }
    }
    if eye.clicked() && kind != NodeKind::ReferenceNode {
        pending.push(Box::new(move |m, _| run(actions::toggle_visibility(m, n))));
        return;
    }
    if resp.double_clicked() && !searching && !locked {
        st.renaming = Some((n, map.name(n), false));
    } else if resp.clicked() {
        let (toggle, range) = ui.input(|i| (
            keys.held(Gesture::ToggleSelection, i.modifiers),
            keys.held(Gesture::RangeSelection, i.modifiers),
        ));
        crate::app::transfer::note_pick(ui.ctx(), n);
        let order = order.clone();
        let anchor = st.anchor;
        if !range {
            st.anchor = Some(n);
        }
        pending.push(Box::new(move |map, st| {
            actions::click_select(map, &order, n, toggle, range, anchor);
            if searching {
                if !toggle && !range {
                    st.search.clear();
                }
                st.reveal(map, n);
            }
            st.last_primary = map.selection.primary();
        }));
    }
    if preview.is_some() {
        resp.on_hover_text(t!("Write-protected · select reference"));
        return;
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        let nodes = if selected { map.nodes().iter().copied().filter(|&node| map.selection.contains(node)).collect() } else { vec![n] };
        if !map.persp_camera().is_some_and(|cam| nodes.contains(&cam)) {
            resp.dnd_set_drag_payload(DragNodes(nodes));
        }
    }
    if let Some((target, _, nodes)) = drop_target.filter(|_| ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary))) {
        egui::DragAndDrop::clear_payload(ui.ctx());
        pending.push(Box::new(move |m, st| match actions::move_nodes(m, &nodes.0, target) {
            Ok(count) if count > 0 => {
                let primary = m.selection.primary();
                m.selection.set(nodes.0.iter().copied());
                if let Some(primary) = primary {
                    m.selection.set_primary(primary);
                }
                st.rows_valid = false;
                if let Some(node) = m.selection.primary() {
                    st.reveal(m, node);
                    st.last_primary = Some(node);
                }
            }
            result => run(result),
        }));
    }
    if searching && resp.hovered() {
        resp.clone().on_hover_text(node_path(map, n));
    }
    resp.context_menu(|ui| {
        if !map.selection.contains(n) {
            pending.push(Box::new(move |m, _| m.selection.set([n])));
        }
        if kind != NodeKind::ReferenceNode && ui.button(t!("{} Rename\tF2", icons::PENCIL_SIMPLE)).clicked() {
            st.renaming = Some((n, map.name(n), false));
            ui.close();
        }
        let vis = if map.own_visibility(n) { t!("Hide") } else { t!("Show") };
        if kind != NodeKind::ReferenceNode && ui.button(format!("{} {vis}", icons::EYE)).clicked() {
            pending.push(Box::new(move |m, _| run(actions::toggle_visibility(m, n))));
            ui.close();
        }
        if row.has_children && kind != NodeKind::ReferenceNode && ui.button(t!("{} Show with children", icons::EYE)).on_hover_text(t!("Makes the selection and everything below it visible")).clicked() {
            pending.push(Box::new(|m, _| match actions::show_with_children(m, &m.selection.nodes().to_vec()) {
                Ok(n) => tracing::info!(success = true, "{}", t!("{n} object(s) shown")),
                Err(e) => tracing::error!("{}", t!("Show: {e}")),
            }));
            ui.close();
        }
        if ui.button(t!("{} Focus\tF", icons::CROSSHAIR)).clicked() {
            st.request_focus = true;
            ui.close();
        }
        if row.has_children && ui.button(t!("{} Expand all", icons::CARET_DOUBLE_DOWN)).clicked() {
            st.set_subtree_expanded(map, n, true);
            ui.close();
        }
        ui.separator();
        let node = kind != NodeKind::ReferenceNode;
        for (enabled, edit, caption) in [
            (node, ObjectEdit::Duplicate, t!("Duplicate")),
            (node, ObjectEdit::Copy, t!("Copy")),
            (st.can_paste, ObjectEdit::Paste, t!("Insert")),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(caption).shortcut_text(keys.text(edit.into()))).clicked() {
                st.request = Some(Request::Edit(edit));
                ui.close();
            }
        }
        ui.separator();
        if ui.button(t!("{} Group", icons::FOLDER_PLUS)).on_hover_text(t!("Puts the selection into a new transform group")).clicked() {
            pending.push(Box::new(|m, st| match m.group_nodes(&m.selection.nodes().to_vec(), "Group") {
                Ok(_) => st.request_rename = true,
                Err(e) => tracing::error!("{}", t!("Group: {e}")),
            }));
            ui.close();
        }
        if map.parent(n).is_some() && ui.button(t!("Move to top level")).clicked() {
            pending.push(Box::new(move |m, _| {
                let nodes = m.selection.nodes().to_vec();
                run(actions::move_nodes(m, &nodes, DropTarget::Into(None)));
            }));
            ui.close();
        }
        if ui.button(t!("{} Freeze transformations…", icons::ARROW_COUNTER_CLOCKWISE)).on_hover_text(t!("Sets position, rotation or scale to 0 or 1; the object still looks the same")).clicked() {
            st.request = Some(Request::Freeze);
            ui.close();
        }
        if ui.add_enabled(map.transferable(n, Group::Material), egui::Button::new(t!("{} Copy material", icons::PALETTE)))
            .on_hover_text(t!("Then click the object that gets the materials")).on_disabled_hover_text(t!("The object has no material")).clicked() {
            st.request = Some(Request::CopyMaterial(n));
            ui.close();
        }
        if ui.button(t!("{} Transfer attributes…", icons::PAINT_ROLLER)).on_hover_text(t!("Opens the tool from the toolbar with this object as the source")).clicked() {
            st.request = Some(Request::TransferAttributes(n));
            ui.close();
        }
        ui.separator();
        if ui.button(t!("{} Delete\tDel", icons::TRASH)).clicked() {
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

    #[test]
    fn reference_preview_has_only_one_selection_target() {
        let dir = crate::references::tests::temp_dir("preview");
        let p = crate::references::tests::write_i3d(
            &dir,
            "preview",
            "",
            "",
            r#"<TransformGroup name="parent" nodeId="1"><TransformGroup name="child" nodeId="2"/></TransformGroup>"#,
            vec![],
        );
        let mut map = crate::loader::new_map(Default::default()).map;
        let root = map.import_i3d(&p, true).unwrap()[0];
        let mut refs = crate::references::tests::lib();
        refs.request_map(&map);
        let mut state = ScenegraphState::default();
        state.set_expanded(root, true);
        state.update_previews(&map, &refs);
        refs.load_blocking(&mut crate::references::tests::fake_upload(&mut 0));
        state.update_previews(&map, &refs);
        assert_eq!(state.rows.len(), 2, "Untergruppen sind zunächst eingeklappt");
        state.set_subtree_expanded(&map, root, true);
        state.update_previews(&map, &refs);
        assert_eq!(state.rows.iter().map(|r| (r.node, r.depth)).collect::<Vec<_>>(), [(root, 0), (root, 1), (root, 2)]);
        assert_eq!(&*state.order, &[root]);
        assert_eq!(map.children(root).len(), 0);
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let output = ctx.run_ui(Default::default(), |outer| {
            egui::CentralPanel::default().show(outer, |panel| {
                ui(panel, &mut state, Some((&mut map, &refs)), &theme, &Keybinds::default());
            });
        });
        let positions = |label: &str| output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.x),
            _ => None,
        }).collect::<Vec<_>>();
        let locks = positions(icons::LOCK_SIMPLE);
        assert_eq!(locks.len(), 3, "Schloss muss in einer eigenen Spalte stehen");
        assert!(locks.iter().all(|x| *x == locks[0]));
        assert_eq!(positions("child")[0] - positions("parent")[0], 14.0);
        assert_eq!(positions("parent")[0] - positions("preview")[0], 14.0);
    }

    #[test]
    fn persp_is_pinned_but_deletable_and_custom_camera_can_move() {
        let mut map = doc(r#"<i3D><Scene><TransformGroup name="mod" nodeId="1"/></Scene></i3D>"#);
        let mut camera = crate::camera::EditorCamera::default();
        crate::app::install_camera(&mut map, &mut camera);
        let rows = flatten(&map, &HashSet::new());
        assert_eq!(names(&map, &rows), ["mod", "persp"]);
        assert!(!map.is_modified());
        let cam = rows[1].node;
        assert!(!map.own_visibility(cam));
        assert!(!actions::can_drop(&map, &[cam], DropTarget::Into(Some(rows[0].node))));
        assert_eq!(actions::move_nodes(&mut map, &[cam], DropTarget::Before(rows[0].node)).unwrap(), 0);
        assert!(!actions::can_drop(&map, &[rows[0].node], DropTarget::After(cam)));
        crate::app::create_camera(&mut map, camera).unwrap();
        let custom = map.selection.primary().unwrap();
        assert_eq!(map.roots(), [rows[0].node, custom, cam]);
        assert!(map.undo());
        assert_eq!(map.roots(), [rows[0].node, cam]);
        assert!(map.redo());
        assert_eq!(map.roots(), [rows[0].node, custom, cam]);
        assert_eq!(actions::move_nodes(&mut map, &[custom], DropTarget::Before(rows[0].node)).unwrap(), 1);
        map.selection.set([cam]);
        actions::delete_selection(&mut map).unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("be-persp-{}.i3d", std::process::id()));
        crate::app::save_map(&mut map, &path, camera.to_persp()).unwrap();
        let mut back = doc(&std::fs::read_to_string(&path).unwrap());
        std::fs::remove_file(path).unwrap();
        crate::app::install_camera(&mut back, &mut camera);
        assert_eq!(names(&back, &flatten(&back, &HashSet::new())), ["Camera", "mod"]);
    }

    #[test]
    fn existing_persp_moves_to_end_on_open() {
        let mut map = doc(r#"<i3D><Scene><Camera name="persp" nodeId="2"/><TransformGroup name="mod" nodeId="1"/></Scene></i3D>"#);
        crate::app::install_camera(&mut map, &mut crate::camera::EditorCamera::default());
        assert_eq!(names(&map, &flatten(&map, &HashSet::new())), ["mod", "persp"]);
        assert!(!map.is_modified());
    }

    #[test]
    fn drag_follows_pointer_and_only_drops_on_a_row() {
        let mut map = doc(XML);
        let node = map.find_by_name("a").unwrap();
        let root = map.parent(node).unwrap();
        let lod = map.find_by_name("lod").unwrap();
        let mut state = ScenegraphState::default();
        state.set_expanded(root, true);
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 600.0));
        let blank = egui::pos2(150.0, 350.0);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let mut draw = |events| {
            ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |outer| {
                egui::CentralPanel::default()
                    .show(outer, |panel| ui(panel, &mut state, Some((&mut map, &crate::references::tests::lib())), &theme, &Keybinds::default()));
            })
        };
        let layout = draw(vec![]);
        let row_position = |label: &str| {
            layout
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(egui::pos2(150.0, t.pos.y + t.galley.size().y / 2.0)),
                    _ => None,
                })
                .expect("scenegraph row")
        };
        let from = row_position("a");
        let to = row_position("lod");
        let _ = draw(vec![egui::Event::PointerMoved(from), button(from, true)]);
        let held = draw(vec![egui::Event::PointerMoved(blank)]);
        assert!(egui::DragAndDrop::has_payload_of_type::<DragNodes>(&ctx));
        assert!(held.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.pos.y > blank.y && t.galley.text().ends_with("  a"))));
        let _ = draw(vec![button(blank, false)]);
        let _ = draw(vec![egui::Event::PointerMoved(from), button(from, true)]);
        let _ = draw(vec![egui::Event::PointerMoved(to)]);
        let _ = draw(vec![button(to, false)]);
        assert_eq!(map.parent(node), Some(lod));
        assert!(map.undo());
        assert_eq!(map.parent(node), Some(root));
        assert!(!map.can_undo(), "Ablegen unter dem Baum hat den Knoten nicht verschoben");
    }

    #[test]
    fn multi_selection_drops_into_gap_between_siblings() {
        let mut map = doc(r#"<i3D><Scene>
            <TransformGroup name="Quelle"><TransformGroup name="eins"/><TransformGroup name="zwei"/></TransformGroup>
            <TransformGroup name="Ziel"><TransformGroup name="vorher"/><TransformGroup name="nachher"/></TransformGroup>
        </Scene></i3D>"#);
        let node = |name| map.find_by_name(name).unwrap();
        let (source, target, first, second, before, after) = (node("Quelle"), node("Ziel"), node("eins"), node("zwei"), node("vorher"), node("nachher"));
        map.selection.set([second, first]);
        let mut state = ScenegraphState::default();
        state.set_expanded(source, true);
        state.set_expanded(target, true);
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 600.0));
        let mut draw = |events| {
            ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |outer| {
                egui::CentralPanel::default()
                    .show(outer, |panel| ui(panel, &mut state, Some((&mut map, &crate::references::tests::lib())), &theme, &Keybinds::default()));
            })
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let layout = draw(vec![]);
        let center_y = |name| {
            layout
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == name => Some(t.pos.y + t.galley.size().y / 2.0),
                    _ => None,
                })
                .unwrap()
        };
        let source = egui::pos2(150.0, center_y("eins"));
        let gap = egui::pos2(150.0, (center_y("vorher") + center_y("nachher")) / 2.0);
        let _ = draw(vec![egui::Event::PointerMoved(source), button(source, true)]);
        let _ = draw(vec![egui::Event::PointerMoved(gap)]);
        let _ = draw(vec![button(gap, false)]);
        assert_eq!(map.children(target), [before, first, second, after]);
    }

    #[test]
    fn search_shows_live_results_and_reveals_nested_hit() {
        click_search_hit(false);
    }

    #[test]
    fn search_click_when_hit_is_also_visible_in_tree() {
        click_search_hit(true);
    }

    fn click_search_hit(expanded: bool) {
        let mut map = doc(XML);
        let lod = map.find_by_name("lod").unwrap();
        let hit = map.find_by_name("LOD1").unwrap();
        let mut state = ScenegraphState::default();
        if expanded {
            state.set_subtree_expanded(&map, map.find_by_name("root").unwrap(), true);
        }
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 600.0));
        let mut draw = |events| {
            ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |outer| {
                egui::CentralPanel::default()
                    .show(outer, |panel| ui(panel, &mut state, Some((&mut map, &crate::references::tests::lib())), &theme, &Keybinds::default()));
            })
        };
        let text_position = |layout: &egui::FullOutput, suffix: &str| {
            layout
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(suffix) => Some(t.pos + t.galley.size() * 0.5),
                    _ => None,
                })
                .expect("visible label")
        };
        let click = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let search = text_position(&draw(vec![]), "Search");
        let _ = draw(vec![egui::Event::PointerMoved(search), click(search, true)]);
        let _ = draw(vec![click(search, false)]);
        let results = draw(vec![egui::Event::Text("LOD1".into())]);
        let results = if expanded { draw(vec![]) } else { results };
        let result = text_position(&results, "LOD1  ·  root / lod");
        let _ = draw(vec![egui::Event::PointerMoved(result), click(result, true)]);
        let _ = draw(vec![click(result, false)]);
        assert_eq!(map.selection.primary(), Some(hit));
        assert!(state.expanded.contains(&lod));
        assert!(state.search.is_empty(), "Treffer gewählt, Suche beendet");
    }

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
