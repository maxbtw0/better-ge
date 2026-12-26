//! Attribute der ausgewählten Nodes: Tabs **Transform | Form | Sichtbarkeit
//! Bedingungen | Benutzerattribute** (Felder siehe `scene::attributes`, Zuordnung in `docs/format/i3d-scene.md`).
//! Die rohen XML-Attribute bleiben als einklappbarer Bereich „XML (roh)“ erhalten. Alle Änderungen laufen über
//! Commands (ein Undo-Schritt pro Drag bzw. Eingabe); Standardwerte entfernen das Attribut wie im GE.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use rayon::prelude::*;
use scene::attributes::{self, fmt_hex, FieldKind, FieldSpec, FieldValue, USER_ATTR_TYPES};
use scene::collision::CollisionFlags;
use scene::{Command, MapDocument, NodeId, NodeKind, RigidBody};

use crate::surface_overlay::Cv;
use crate::references::{RefLibrary, RefState};
use crate::camera::{CameraField, FAR, FOV, HEIGHT, NEAR};
use crate::scene_model::kind_icon;
use crate::mask_dialog::MaskDialog;
use crate::theme::Theme;

/// Tab des Attribute-Panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttrTab {
    #[default]
    Transform,
    Camera,
    Form,
    Light,
    NavMesh,
    HeightManipulator,
    RigidBody,
    Visibility,
    User,
}

impl AttrTab {
    const ALL: [AttrTab; 9] = [
        AttrTab::Transform,
        AttrTab::RigidBody,
        AttrTab::Camera,
        AttrTab::Form,
        AttrTab::Light,
        AttrTab::NavMesh,
        AttrTab::HeightManipulator,
        AttrTab::Visibility,
        AttrTab::User,
    ];

    fn label(self) -> &'static str {
        match self {
            AttrTab::Transform => "Transform",
            AttrTab::Camera => t!("Camera"),
            AttrTab::Form => t!("Shape"),
            AttrTab::Light => t!("Light"),
            AttrTab::NavMesh => t!("Nav Mesh"),
            AttrTab::HeightManipulator => t!("Height manipulator"),
            AttrTab::RigidBody => t!("Rigid Body"),
            AttrTab::Visibility => t!("Visibility conditions"),
            AttrTab::User => t!("User attributes"),
        }
    }
}

#[derive(Default)]
pub struct AttributesState {
    pub shadow_view: (f32, f32),
    /// Im Viewport gewählter CV einer Spline-Oberfläche.
    pub surface_cv: Option<Cv>,
    pub tab: AttrTab,
    new_name: String,
    new_value: String,
    new_user_name: String,
    new_user_type: usize,
    new_user_value: String,
    /// (shapeId, Knotenanzahl) → Anzahl Shapes mit dieser shapeId.
    instances: Option<(String, usize, usize)>,
    /// Offener Bit-Dialog („…“ neben Kollisionsfiltergruppe/-maske).
    mask_dialog: Option<(&'static str, MaskDialog)>,
}

/// Bit-Namen und Presets: `shared/collisionMaskFlags.xml` des neuesten installierten Farming-GE, sonst die
/// eingebaute Tabelle (GE 10.0.14). Einmal pro Programmstart geladen.
pub fn collision_flags() -> &'static CollisionFlags {
    static FLAGS: std::sync::OnceLock<CollisionFlags> = std::sync::OnceLock::new();
    FLAGS.get_or_init(|| {
        let f = CollisionFlags::load_installed(&scene::collision::default_ge_dirs());
        match &f.source {
            Some(p) => tracing::info!("{}", t!("Collision flags from {}", p.display())),
            None => tracing::info!("{}", t!("Collision flags: built-in table (GE 10.0.14), no GIANTS Editor found")),
        }
        f
    })
}

thread_local! {
    /// Knoten, für die Änderungen während [`rigid_only`] gelten.
    static RIGID_NODES: std::cell::RefCell<Option<Vec<NodeId>>> = const { std::cell::RefCell::new(None) };
}

/// Während `f` (Rigid-Body-Tab) gelten Änderungen nur für die ausgewählten Rigid Bodies.
fn rigid_only(map: &mut MapDocument, node: NodeId, f: impl FnOnce(&mut MapDocument)) {
    let nodes = edit_nodes(map, &node).iter().copied().filter(|&n| n == node || map.is_rigid_body(n)).collect();
    RIGID_NODES.set(Some(nodes));
    f(map);
    RIGID_NODES.set(None);
}

fn run<T>(r: Result<T, scene::SceneError>) {
    if let Err(e) = r {
        tracing::error!("{e}");
    }
}

/// Knoten, auf die eine Änderung wirkt: die ganze Auswahl (im Rigid-Body-Tab nur deren Rigid Bodies).
fn edit_nodes<'a>(map: &'a MapDocument, node: &'a NodeId) -> Cow<'a, [NodeId]> {
    if let Some(nodes) = RIGID_NODES.with_borrow(Clone::clone) {
        return nodes.into();
    }
    if map.selection.contains(*node) && map.selection.nodes().iter().all(|&n| map.is_node(n)) {
        map.selection.nodes().into()
    } else {
        std::slice::from_ref(node).into()
    }
}

/// Weicht der Wert bei einem der bearbeiteten Knoten ab? Läuft für jedes Feld in jedem Bild, bei großer Auswahl parallel.
fn mixed<T: PartialEq + Sync>(map: &MapDocument, node: NodeId, primary: &T, value: impl Fn(NodeId) -> T + Sync) -> bool {
    edit_nodes(map, &node).par_iter().with_min_len(512).any(|&n| n != node && value(n) != *primary)
}

fn set_attr(map: &mut MapDocument, node: NodeId, name: &str, value: Option<String>) {
    let field = [FOV, NEAR, FAR, HEIGHT].into_iter().find(|f| f.name == name);
    let edits: Vec<_> = edit_nodes(map, &node)
        .iter()
        .copied()
        .filter_map(|node| {
            let mut value = value.clone();
            if map.kind(node) == NodeKind::Camera {
                if name == "scale" && value.is_some() {
                    return None;
                }
                if let (Some(field), Some(text)) = (field, &value) {
                    let number = text.trim().replace(',', ".").parse::<f64>().ok()?;
                    value = Some(field.validate(number).to_string());
                }
            }
            (map.attr(node, name) != value).then(|| Command::SetAttribute { node, name: name.into(), value })
        })
        .collect();
    if !edits.is_empty() {
        run(map.execute_all(&t!("Attribute {name}"), edits));
    }
}

fn edit_each(map: &mut MapDocument, node: NodeId, label: &str, mut edit: impl FnMut(&mut MapDocument, NodeId) -> Result<(), scene::SceneError>) {
    let nodes = edit_nodes(map, &node).into_owned();
    run(map.with_transaction(label, |map| nodes.into_iter().try_for_each(|node| edit(map, node))));
}

/// Benutzerattribut `name` aller bearbeiteten Knoten: `edit` macht aus dem bisherigen das neue (Typ, Wert).
fn edit_user_attribute(map: &mut MapDocument, node: NodeId, name: &str, edit: impl Fn(Option<&scene::UserAttr>) -> Option<(String, String)>) {
    let nodes = edit_nodes(map, &node).into_owned();
    let mut edits = Vec::with_capacity(nodes.len());
    for (node, attrs) in nodes.iter().zip(map.user_attributes_of(&nodes)) {
        let old = attrs.iter().find(|a| a.name == name);
        let value = edit(old);
        if old.is_some() || value.is_some() {
            edits.push(scene::UserAttrEdit { node: *node, name: name.into(), value });
        }
    }
    let label = if edits.iter().all(|e| e.value.is_none()) { t!("Remove user attribute") } else { t!("User attribute") };
    run(map.edit_user_attributes(label, &edits));
}

/// Einzeiliges Textfeld, das erst bei Enter/Fokusverlust einen Wert liefert (Esc verwirft).
pub fn commit_edit(ui: &mut egui::Ui, id: egui::Id, current: &str, width: f32) -> Option<String> {
    edit_text(ui, id, current, width, "", false)
}

fn edit_text(ui: &mut egui::Ui, id: egui::Id, current: &str, width: f32, hint: &str, mixed: bool) -> Option<String> {
    let initial = if mixed { "" } else { current };
    let mut buf = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| initial.to_string());
    let r = ui.add(egui::TextEdit::singleline(&mut buf).id(id).hint_text(hint).desired_width(width));
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !esc && (buf != initial || (mixed && ui.input(|i| i.key_pressed(egui::Key::Enter)))) {
            return Some(buf);
        }
    }
    None
}

pub fn ui(ui: &mut egui::Ui, st: &mut AttributesState, map: Option<&mut MapDocument>, refs: Option<&RefLibrary>, theme: &Theme) {
    let Some(map) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new(t!("No I3D loaded")).color(theme.text_weak.c()));
        return;
    };
    let Some(node) = map.selection.primary().filter(|&n| !map.document().is_removed(n)) else {
        ui.add_space(8.0);
        ui.label(RichText::new(t!("No object selected")).color(theme.text_weak.c()));
        return;
    };
    let is_node = map.is_node(node);
    ui.horizontal(|ui| {
        ui.label(RichText::new(kind_icon(map.kind(node))).size(theme.font_size + 4.0));
        let name = map.name(node);
        ui.label(RichText::new(if name.is_empty() { "–".to_string() } else { name }).strong().size(theme.font_size + 2.0));
        ui.label(RichText::new(map.tag(node)).color(theme.text_weak.c()));
        if map.selection.len() > 1 {
            ui.label(RichText::new(t!("(+{} more)", map.selection.len() - 1)).color(theme.text_weak.c()));
        }
    });
    if is_node && map.kind(node) == NodeKind::ReferenceNode {
        reference_info(ui, map, node, refs, theme);
    }
    if is_node && map.selection.nodes().iter().any(|&n| map.kind(n) == NodeKind::ReferenceNode) {
        ui.weak(t!("Reference locked · transformation only"));
        transform_grid(ui, map, node);
        return;
    }
    if is_node {
        let kind = map.kind(node);
        let kind = edit_nodes(map, &node).iter().all(|&n| map.kind(n) == kind).then_some(kind);
        let rigid = map.is_rigid_body(node);
        st.tab = visible_tab(st.tab, kind, rigid);
        ui.horizontal_wrapped(|ui| {
            for t in AttrTab::ALL {
                if visible_tab(t, kind, rigid) != t {
                    continue;
                }
                ui.selectable_value(&mut st.tab, t, t.label());
            }
        });
        ui.separator();
    }
    let selection_id = egui::Id::new(map.selection.nodes());
    egui::ScrollArea::vertical().id_salt("attributes").auto_shrink([false, false]).show(ui, |ui| {
        ui.push_id(selection_id, |ui| {
            if is_node {
                match st.tab {
                    AttrTab::Transform => transform_tab(ui, map, node, theme),
                    AttrTab::Camera => camera_tab(ui, map, node),
                    AttrTab::Form => form_tab(ui, st, map, node, theme),
                    AttrTab::Light => light_tab(ui, map, node, st.shadow_view),
                    AttrTab::NavMesh => nav_mesh_tab(ui, map, node, theme),
                    AttrTab::HeightManipulator => height_manipulator_tab(ui, map, node, theme),
                    AttrTab::RigidBody => rigid_only(map, node, |map| rigid_body_tab(ui, st, map, node, theme)),
                    AttrTab::Visibility => visibility_tab(ui, map, node, theme),
                    AttrTab::User => user_tab(ui, st, map, node, theme),
                }
                ui.add_space(6.0);
            }
            raw_xml(ui, st, map, node, !is_node);
        })
    });
}

/// Tab, der für die Auswahl angezeigt wird: Kameras haben „Kamera“, Lichter „Licht“, Navigationsmeshes „Nav Mesh“ und Höhenmanipulatoren ihren eigenen statt
/// „Form“ (wie GE); „Rigid Body“ nur, solange der primäre Knoten ein Rigid Body ist. `kind` ist die gemeinsame Art der Auswahl.
pub fn visible_tab(tab: AttrTab, kind: Option<NodeKind>, rigid: bool) -> AttrTab {
    let own = match kind {
        Some(NodeKind::Camera) => AttrTab::Camera,
        Some(NodeKind::Light) => AttrTab::Light,
        Some(NodeKind::NavigationMesh) => AttrTab::NavMesh,
        Some(NodeKind::HeightManipulator) => AttrTab::HeightManipulator,
        _ => AttrTab::Form,
    };
    match tab {
        AttrTab::RigidBody if !rigid => AttrTab::Transform,
        AttrTab::Form => own,
        AttrTab::Camera | AttrTab::Light | AttrTab::NavMesh | AttrTab::HeightManipulator if tab != own => AttrTab::Transform,
        t => t,
    }
}

// ------------------------------------------------------------------ Referenz

/// Zustand der Referenzdatei eines ReferenceNode als Text (für Panel und Tests).
pub fn reference_status(map: &MapDocument, node: NodeId, refs: Option<&RefLibrary>) -> (String, String) {
    let Some(f) = map.reference_file(node) else {
        return ("–".into(), t!("no valid referenceId/<File>").into());
    };
    let state = match refs.and_then(|r| r.node_file(map, node).map(|i| (r, i))) {
        None => t!("not requested").to_string(),
        Some((r, i)) => match &r.files()[i].state {
            RefState::Pending => t!("loading …").to_string(),
            RefState::Missing => t!("File missing").to_string(),
            RefState::Failed(e) => t!("Error: {e}"),
            RefState::Loaded(l) => {
                let inst = r.flat(i).len();
                t!("loaded – {} nodes, {} meshes, {} instances (including nested), {} triangles", l.node_count, l.meshes, inst, l.triangles)
            }
        },
    };
    (f.filename.clone(), state)
}

fn reference_info(ui: &mut egui::Ui, map: &MapDocument, node: NodeId, refs: Option<&RefLibrary>, theme: &Theme) {
    let (file, state) = reference_status(map, node, refs);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t!("{} Reference", icons::LINK)).strong());
            ui.label(RichText::new(&file).monospace());
        });
        if let Some(f) = map.reference_file(node) {
            ui.label(RichText::new(f.path.display().to_string()).small().color(theme.text_weak.c()));
        }
        ui.label(RichText::new(state).color(theme.text_weak.c()));
        ui.label(
            RichText::new(t!("Content is read-only (not changed when saving); transform/visibility affect all instances."))
                .small()
                .color(theme.text_weak.c()),
        );
    });
    ui.add_space(4.0);
}

// ------------------------------------------------------------------ Bausteine

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([12.0, 4.0]).striped(false).show(ui, add);
}

fn tip(spec: &FieldSpec) -> String {
    format!("XML: {} {}", spec.name, if spec.verified { "[V]" } else { t!("[H] name/default unconfirmed") })
}

fn readonly(ui: &mut egui::Ui, label: &str, value: impl Into<String>, theme: &Theme) {
    ui.label(RichText::new(label).color(theme.text_weak.c()));
    ui.add(egui::Label::new(RichText::new(value.into()).monospace().color(theme.text_weak.c())).selectable(true));
    ui.end_row();
}

fn field_label(ui: &mut egui::Ui, spec: &FieldSpec) {
    ui.label(i18n::tr(spec.label)).on_hover_text(tip(spec));
}

fn hex_field(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, spec: &'static FieldSpec, cur: FieldValue, mixed: bool) {
    let id = ui.id().with(("field", node, spec.name));
    let text = match cur {
        // GE zeigt die Masken ohne 0x (`ff`)
        FieldValue::Hex(v) if matches!(spec.kind, FieldKind::HexDefault { .. }) => format!("{v:x}"),
        FieldValue::Hex(v) => fmt_hex(v),
        _ => String::new(),
    };
    if let Some(nv) = edit_text(ui, id, &text, 120.0, if mixed { t!("Mixed") } else { t!("Default") }, mixed) {
        let t = nv.trim();
        let val = if t.is_empty() {
            Some(FieldValue::Unset)
        } else {
            attributes::parse_hex_input(t).map(FieldValue::Hex)
        };
        match val {
            Some(v) => set_attr(map, node, spec.name, spec.format(&v)),
            None => tracing::warn!("{}", t!("{}: not a hex value: {t:?}", i18n::tr(spec.label))),
        }
    }
}

/// Zeile für ein einfaches Feld (Checkbox, Zahl, Hex, Text).
fn field_row(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, name: &str) {
    let Some(spec) = attributes::field(name) else { return };
    field_label(ui, spec);
    let id = ui.id().with(("field", node, spec.name));
    let cur = map.field_value(node, spec);
    let mixed = mixed(map, node, &cur, |n| map.field_value(n, spec));
    let hint = if mixed {
        t!("Mixed")
    } else {
        "–"
    };
    match spec.kind {
        FieldKind::Bool { .. } => {
            let mut v = !mixed && cur == FieldValue::Bool(true);
            if ui.add(egui::Checkbox::new(&mut v, "").indeterminate(mixed)).on_hover_text(tip(spec)).changed() {
                set_attr(map, node, spec.name, spec.format(&FieldValue::Bool(v)));
            }
        }
        FieldKind::Num { default: Some(_), int } => {
            let FieldValue::Num(mut v) = cur else { return };
            let ev = numeric_edit(ui, id, &mut v, mixed, if int { 0.1 } else { 1.0 }, 0, if int { 0 } else { 4 });
            apply_field_edit(map, node, spec, FieldValue::Num(v), ev);
        }
        FieldKind::Num { default: None, int } => {
            let text = match cur {
                FieldValue::Num(v) if int => format!("{}", v as i64),
                FieldValue::Num(v) => scene::math::fmt_g(v as f32),
                _ => String::new(),
            };
            if let Some(nv) = edit_text(ui, id, &text, 120.0, hint, mixed) {
                let t = nv.trim();
                let val = if t.is_empty() { Some(FieldValue::Unset) } else { t.parse::<f64>().ok().map(FieldValue::Num) };
                match val {
                    Some(v) => set_attr(map, node, spec.name, spec.format(&v)),
                    None => tracing::warn!("{}", t!("{}: not a number: {t:?}", i18n::tr(spec.label))),
                }
            }
        }
        FieldKind::Hex | FieldKind::HexDefault { .. } => hex_field(ui, map, node, spec, cur, mixed),
        FieldKind::Text => {
            let text = match cur {
                FieldValue::Text(t) => t,
                _ => String::new(),
            };
            if let Some(nv) = edit_text(ui, id, &text, 160.0, hint, mixed) {
                set_attr(map, node, spec.name, spec.format(&FieldValue::Text(nv)));
            }
        }
        FieldKind::NumAlways { int, .. } => {
            let FieldValue::Num(mut v) = cur else { return };
            let speed = if int { 0.1 } else { (v.abs() * 0.01).clamp(1e-4, 1.0) };
            let ev = numeric_edit(ui, id, &mut v, mixed, speed, 0, if int { 0 } else { 6 });
            if int {
                v = v.round();
            }
            apply_field_edit(map, node, spec, FieldValue::Num(v), ev);
        }
        FieldKind::Choice { options, .. } => {
            let cur_text = match &cur {
                FieldValue::Text(t) if !mixed => t.clone(),
                _ => String::new(),
            };
            let mut sel = cur_text.clone();
            egui::ComboBox::from_id_salt(id).selected_text(if mixed { t!("Mixed") } else { sel.as_str() }).width(120.0).show_ui(ui, |ui| {
                for o in options {
                    ui.selectable_value(&mut sel, o.to_string(), *o);
                }
            });
            if sel != cur_text {
                if spec.name == "type" {
                    let kind = sel.clone();
                    edit_each(map, node, t!("Light type"), |map, n| map.set_light_type(n, &kind));
                } else {
                    set_attr(map, node, spec.name, spec.format(&FieldValue::Text(sel)));
                }
            }
        }
        FieldKind::Color { .. } => {
            let FieldValue::Color(c) = cur else { return };
            ui.horizontal(|ui| {
                let colors = [egui::Color32::from_rgb(226, 86, 80), egui::Color32::from_rgb(90, 190, 90), egui::Color32::from_rgb(80, 132, 240)];
                let mut v = c;
                let mut ev = DragEvents::default();
                for i in 0..3 {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(2.0, ui.spacing().interact_size.y), egui::Sense::hover());
                    ui.painter().rect_filled(r, 0.0, colors[i]);
                    let e = numeric_edit(ui, id.with(i), &mut v[i], mixed, 0.01, 0, 6);
                    v[i] = v[i].max(0.0);
                    ev.started |= e.started;
                    ev.changed |= e.changed;
                    ev.stopped |= e.stopped;
                }
                // Farbwähler (… im GE); Werte > 1 (HDR) bleiben über die Zahlenfelder möglich.
                let mut rgb = [c[0] as f32, c[1] as f32, c[2] as f32].map(|x| x.clamp(0.0, 1.0));
                let r = egui::color_picker::color_edit_button_rgb(ui, &mut rgb);
                if r.changed() {
                    v = rgb.map(f64::from);
                    ev.changed = true;
                }
                apply_field_edit(map, node, spec, FieldValue::Color(v), ev);
            });
        }
    }
    ui.end_row();
}

/// Drag-Zustand eines Eingabefelds in einem Frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragEvents {
    pub started: bool,
    pub changed: bool,
    pub stopped: bool,
}

impl DragEvents {
    pub fn of(r: &egui::Response) -> DragEvents {
        DragEvents { started: r.drag_started(), changed: r.changed(), stopped: r.drag_stopped() }
    }

    /// `edit` bei einer Änderung; ein ganzes Ziehen ist ein Undo-Schritt.
    pub fn apply(self, map: &mut MapDocument, label: &str, edit: impl FnOnce(&mut MapDocument)) {
        if self.started {
            map.begin_transaction(label);
        }
        if self.changed {
            edit(map);
        }
        if self.stopped {
            map.commit_transaction();
        }
    }
}

/// Wendet eine Transform-Änderung an: Drag-Beginn öffnet eine Transaktion, Drag-Ende schließt sie
/// (ein Undo-Schritt pro Drag); Tastatureingabe ohne Drag ist ein eigener Schritt.
fn apply_transform_edit(map: &mut MapDocument, node: NodeId, axes: [Option<f32>; 9], ev: DragEvents) {
    ev.apply(map, t!("Transform"), |map| {
        // Immer alle Knoten, auch gerade unveränderte: Schritte eines Ziehens an denselben Knoten ersetzen sich.
        let mut changed = false;
        let nodes: Vec<_> = edit_nodes(map, &node)
            .iter()
            .copied()
            .map(|node| {
                let old = map.local_transform(node);
                let mut transform = old;
                for (vector, axes) in [&mut transform.translation, &mut transform.rotation_deg, &mut transform.scale].into_iter().zip(axes.chunks_exact(3)) {
                    for (i, &v) in axes.iter().enumerate() {
                        if let Some(v) = v {
                            vector[i] = v;
                        }
                    }
                }
                if map.kind(node) == NodeKind::Camera {
                    transform.scale = old.scale;
                }
                changed |= old != transform;
                (node, transform)
            })
            .collect();
        if changed {
            run(map.execute(Command::SetTransforms { nodes }));
        }
    });
}

/// Wie [`apply_transform_edit`] für ein Attributfeld (Standardwert entfernt das Attribut).
pub fn apply_field_edit(map: &mut MapDocument, node: NodeId, spec: &FieldSpec, v: FieldValue, ev: DragEvents) {
    ev.apply(map, i18n::tr(spec.label), |map| set_attr(map, node, spec.name, spec.format(&v)));
}

fn numeric_edit(ui: &mut egui::Ui, id: egui::Id, value: &mut f64, mixed: bool, speed: f64, min_decimals: usize, max_decimals: usize) -> DragEvents {
    if mixed {
        let changed =
            edit_text(ui, id, "", 42.0, "–", true).and_then(|v| v.trim().replace(',', ".").parse::<f64>().ok()).filter(|v| v.is_finite()).is_some_and(|v| {
                *value = v;
                true
            });
        return DragEvents { changed, ..Default::default() };
    }
    let r = ui.add(egui::DragValue::new(value).speed(speed).min_decimals(min_decimals).max_decimals(max_decimals).update_while_editing(false));
    DragEvents { started: r.drag_started(), changed: r.changed(), stopped: r.drag_stopped() }
}

fn vec3_row(ui: &mut egui::Ui, label: &str, v: scene::glam::Vec3, mixed: [bool; 3], speed: f64, ev: &mut DragEvents) -> [Option<f32>; 3] {
    ui.label(label);
    // Feste Achsfarben, unabhängig von der Akzentfarbe.
    let colors = [egui::Color32::from_rgb(226, 86, 80), egui::Color32::from_rgb(90, 190, 90), egui::Color32::from_rgb(80, 132, 240)];
    let edits = std::array::from_fn(|i| {
        let color = colors[i];
        ui.horizontal(|ui| {
            // Farbiger Achsenstrich wie im GE (rot/grün/blau).
            let (r, _) = ui.allocate_exact_size(egui::vec2(2.0, ui.spacing().interact_size.y), egui::Sense::hover());
            ui.painter().rect_filled(r, 0.0, color);
            let mut axis = f64::from(v[i]);
            let r = numeric_edit(ui, ui.id().with((label, i)), &mut axis, mixed[i], speed, 1, 4);
            ev.started |= r.started;
            ev.changed |= r.changed;
            ev.stopped |= r.stopped;
            let axis = axis as f32;
            (r.changed && axis.is_finite()).then_some(axis)
        })
        .inner
    });
    ui.end_row();
    edits
}

fn section(ui: &mut egui::Ui, title: &str, theme: &Theme) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().size(theme.font_size + 1.0).color(theme.text_strong.c()));
}

// ------------------------------------------------------------------ Tabs

fn transform_grid(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId) {
    egui::Grid::new("attr-transform").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
        let t = map.local_transform(node);
        let rows = |t: scene::Transform| [t.translation, t.rotation_deg, t.scale];
        let own = rows(t);
        let different = edit_nodes(map, &node)
            .par_iter()
            .with_min_len(512)
            .map(|&n| {
                let other = rows(map.local_transform(n));
                [0, 1, 2].map(|i| [0, 1, 2].map(|axis| own[i][axis] != other[i][axis]))
            })
            .reduce(|| [[false; 3]; 3], |a, b| [0, 1, 2].map(|i| [0, 1, 2].map(|axis| a[i][axis] | b[i][axis])));
        let mut ev = DragEvents::default();
        let mut axes = [None; 9];
        axes[..3].copy_from_slice(&vec3_row(ui, t!("Move"), t.translation, different[0], 0.1, &mut ev));
        axes[3..6].copy_from_slice(&vec3_row(ui, t!("Rotation"), t.rotation_deg, different[1], 1.0, &mut ev));
        if edit_nodes(map, &node).iter().any(|&n| map.kind(n) == NodeKind::Camera) {
            ui.disable();
        }
        axes[6..].copy_from_slice(&vec3_row(ui, t!("Scale"), t.scale, different[2], 0.01, &mut ev));
        apply_transform_edit(map, node, axes, ev);
    });
}

fn transform_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    let kind = map.kind(node);
    grid(ui, "attr-t-head", |ui| {
        ui.label("Name");
        let name = map.name(node);
        let different = mixed(map, node, &name, |n| map.name(n));
        if let Some(v) = edit_text(ui, ui.id().with(("name", node)), &name, 200.0, t!("Mixed"), different) {
            set_attr(map, node, "name", Some(v));
        }
        ui.end_row();
        readonly(ui, "ID", map.node_id_attr(node).map_or("–".into(), |v| v.to_string()), theme);
        readonly(ui, t!("Index path"), map.index_path(node).unwrap_or_default(), theme);
        field_row(ui, map, node, "lockedgroup");
    });
    ui.add_space(4.0);
    transform_grid(ui, map, node);
    ui.add_space(4.0);
    grid(ui, "attr-t-body", |ui| {
        ui.label(t!("Visibility"));
        ui.horizontal(|ui| {
            let mut vis = map.own_visibility(node);
            let different = mixed(map, node, &vis, |n| map.own_visibility(n));
            vis &= !different;
            if ui.add(egui::Checkbox::new(&mut vis, "").indeterminate(different)).changed() {
                set_attr(map, node, "visibility", (!vis).then(|| "false".into()));
            }
            if vis && !map.is_visible(node) {
                ui.label(RichText::new(t!("(ancestor hidden)")).color(theme.text_weak.c()));
            }
        });
        ui.end_row();
        for name in ["clipDistance", "minClipDistance", "objectMask", "debugMarkerType", "debugMarkerColor"] {
            field_row(ui, map, node, name);
        }
        if matches!(kind, NodeKind::TransformGroup | NodeKind::Shape) {
            field_row(ui, map, node, "lodDistance");
            ui.label(t!("Rigid Body")).on_hover_text(t!("On = tab “Rigid Body” (new: Static). XML: static / dynamic / kinematic / compoundChild [V]"));
            let mut on = map.is_rigid_body(node);
            let different = mixed(map, node, &on, |n| map.is_rigid_body(n));
            on &= !different;
            if ui.add(egui::Checkbox::new(&mut on, "").indeterminate(different)).changed() {
                edit_each(map, node, t!("Rigid Body"), |map, n| match (on, map.is_rigid_body(n)) {
                    (true, false) => map.set_rigid_body(n, RigidBody::Static),
                    (false, true) => map.set_rigid_body(n, RigidBody::None),
                    _ => Ok(()),
                });
            }
            ui.end_row();
            field_row(ui, map, node, "joint");
        }
    });
    section(ui, t!("Combined values"), theme);
    let c = map.combined_values(node);
    grid(ui, "attr-t-combined", |ui| {
        readonly(ui, t!("Clip distance"), scene::math::fmt_g(c.clip_distance as f32), theme);
        readonly(ui, t!("Min clip distance"), scene::math::fmt_g(c.min_clip_distance as f32), theme);
        readonly(ui, t!("Object mask (hex)"), fmt_hex(c.object_mask.unwrap_or(0)), theme);
    });
    ui.label(RichText::new(t!("[H] minimum/maximum/AND along the ancestors; display only (viewport uses its own values, T6)")).small().color(theme.text_weak.c()));
}

// ------------------------------------------------------------------ Rigid Body

/// Tab „Rigid Body“ wie im GE. Alle Änderungen gelten für die ausgewählten Rigid Bodies ([`rigid_only`]).
fn rigid_body_tab(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    let flags = collision_flags();
    let count = edit_nodes(map, &node).len();
    let selected = map.selection.len().max(1);
    if selected > count {
        ui.label(RichText::new(t!("Applies to {count} of {selected} selected objects (rigid bodies only).")).small().color(theme.text_weak.c()));
    }
    grid(ui, "attr-rigid", |ui| {
        ui.spacing_mut().interact_size.x = 120.0;
        // Typ
        ui.label(t!("Rigid Body Type")).on_hover_text("XML: static / dynamic / kinematic [V]");
        let child = map.document().get_raw(node, "compoundChild") == Some("true");
        if child {
            ui.label(RichText::new(t!("from compound parent")).color(theme.text_weak.c()))
                .on_hover_text(t!("[H] Compound children never have their own type in the base game (284/284)"));
        } else {
            let cur = map.rigid_body(node);
            let mut sel = (!mixed(map, node, &cur, |n| map.rigid_body(n))).then_some(cur);
            let previous = sel;
            egui::ComboBox::from_id_salt(("rigid-type", node)).width(140.0).selected_text(sel.map_or(t!("Mixed"), |r| rigid_label(r))).show_ui(ui, |ui| {
                for rb in [RigidBody::Static, RigidBody::Dynamic, RigidBody::Kinematic] {
                    ui.selectable_value(&mut sel, Some(rb), rigid_label(rb));
                }
            });
            if let Some(rb) = sel.filter(|_| sel != previous) {
                edit_each(map, node, t!("Rigid Body Type"), |map, n| {
                    if map.document().get_raw(n, "compoundChild") == Some("true") {
                        return Ok(());
                    }
                    map.set_rigid_body(n, rb)
                });
            }
        }
        ui.end_row();
        // GE entfernt „Verbindung“ bei Static mit Warnung (T12); vorhandene Altlasten bleiben abwählbar
        let blocked = |n| map.rigid_body(n) == RigidBody::Static && map.document().get_raw(n, "compound") != Some("true");
        let any_static = edit_nodes(map, &node).iter().any(|&n| blocked(n));
        let spec = attributes::field("compound").expect("field");
        if any_static {
            field_label(ui, spec);
            ui.add_enabled(false, egui::Checkbox::new(&mut false, "")).on_disabled_hover_text(t!("Only for Dynamic or Kinematic: a static body cannot be a compound (GE would remove it)."));
            ui.end_row();
        } else {
            field_row(ui, map, node, "compound");
        }
        // Verbindungskind: entfernt Typ und Verbindung (eigene Logik)
        let spec = attributes::field("compoundChild").expect("field");
        field_label(ui, spec);
        let value = |n| map.document().get_raw(n, "compoundChild") == Some("true");
        let mut v = value(node);
        let different = mixed(map, node, &v, value);
        v &= !different;
        if ui.add(egui::Checkbox::new(&mut v, "").indeterminate(different)).on_hover_text(t!("On: type comes from the compound parent (type attribute is removed) [H]")).changed() {
            edit_each(map, node, t!("Compound child"), |map, n| map.set_compound_child(n, v));
        }
        ui.end_row();
        field_row(ui, map, node, "collision");
        field_row(ui, map, node, "trigger");
    });
    ui.add_space(8.0);
    grid(ui, "attr-rigid-filter", |ui| {
        ui.spacing_mut().interact_size.x = 120.0;
        let gspec = attributes::field("collisionFilterGroup").expect("field");
        let mspec = attributes::field("collisionFilterMask").expect("field");
        let filter = |n: NodeId| match (map.field_value(n, gspec), map.field_value(n, mspec)) {
            (FieldValue::Hex(g), FieldValue::Hex(m)) => (g, m),
            _ => (scene::collision::DEFAULT_FILTER, scene::collision::DEFAULT_FILTER),
        };
        let cur = filter(node);
        let different = mixed(map, node, &cur, filter);
        ui.label(t!("Preset")).on_hover_text(match &flags.source {
            Some(p) => t!("Presets from {}", p.display()),
            None => t!("Presets: built-in table (GE 10.0.14), no GIANTS Editor found").into(),
        });
        let current = if different { t!("Mixed").to_string() } else { flags.preset_for(cur.0, cur.1).map_or(String::new(), |p| p.name.clone()) };
        let mut picked = None;
        egui::ComboBox::from_id_salt(("rigid-preset", node)).width(200.0).selected_text(current).show_ui(ui, |ui| {
            for p in &flags.presets {
                let r = ui.selectable_label(!different && (p.group, p.mask) == cur, &p.name);
                let r = r.on_hover_text(t!("{}Group {:x} · mask {:x}", if p.desc.is_empty() { String::new() } else { format!("{}\n", p.desc) }, p.group, p.mask));
                if r.clicked() {
                    picked = Some((p.group, p.mask));
                }
            }
        });
        if let Some((g, m)) = picked {
            edit_each(map, node, t!("Collision filter"), |map, n| map.set_collision_filter(n, g, m));
        }
        ui.end_row();
        for (spec, title, value) in [(gspec, t!("Collision filter group"), cur.0), (mspec, t!("Collision filter mask"), cur.1)] {
            field_label(ui, spec);
            ui.horizontal(|ui| {
                let id = ui.id().with(("field", node, spec.name));
                let text = format!("{value:x}");
                let dmixed = mixed(map, node, &value, |n| match map.field_value(n, spec) {
                    FieldValue::Hex(v) => v,
                    _ => scene::collision::DEFAULT_FILTER,
                });
                if let Some(nv) = edit_text(ui, id, &text, 120.0, if dmixed { t!("Mixed") } else { t!("Default") }, dmixed) {
                    let t = nv.trim();
                    let val = if t.is_empty() { Some(scene::collision::DEFAULT_FILTER) } else { attributes::parse_hex_input(t) };
                    match val {
                        Some(v) => set_attr(map, node, spec.name, spec.format(&FieldValue::Hex(v))),
                        None => tracing::warn!("{}", t!("{}: not a hex value: {t:?}", i18n::tr(spec.label))),
                    }
                }
                if ui.button("…").on_hover_text(t!("Set bits individually")).clicked() {
                    st.mask_dialog = Some((spec.name, MaskDialog::new(title, value, u32::MAX)));
                }
            });
            ui.end_row();
        }
    });
    ui.add_space(8.0);
    grid(ui, "attr-rigid-phys", |ui| {
        ui.spacing_mut().interact_size.x = 120.0;
        for name in ["restitution", "staticFriction", "dynamicFriction", "linearDamping", "angularDamping", "density", "solverIterationCount"] {
            field_row(ui, map, node, name);
        }
        let mass = map.rigid_body_mass(node);
        readonly(ui, t!("Mass"), mass.map_or("–".into(), |(m, _)| scene::math::fmt_g(m as f32)), theme);
        readonly(ui, t!("Center of mass"), mass.map_or("–".into(), |(_, c)| format!("{:.2} {:.2} {:.2}", c[0], c[1], c[2])), theme);
    });
    ui.label(RichText::new(t!("Mass = density × volume (closed mesh, with scale), for compounds including compound children. Center of mass is local.")).small().color(theme.text_weak.c()));
    mask_dialog(ui, st, map, node, Some(flags), theme);
}

/// GE-Beschriftung der Typen (englisch wie im GE-Dropdown).
fn rigid_label(rb: RigidBody) -> &'static str {
    match rb {
        RigidBody::Static => "Static",
        RigidBody::Dynamic => "Dynamic",
        RigidBody::Kinematic => "Kinematic",
        RigidBody::None => "–",
    }
}

/// Beschriftung eines Bits im Dialog: `3: GROUND_TIP_BLOCKING` oder nur `7`.
pub fn bit_label(flags: &CollisionFlags, bit: u32) -> String {
    flags.flag(bit).map_or(bit.to_string(), |f| format!("{bit}: {}", f.name))
}

fn mask_dialog(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, names: Option<&CollisionFlags>, theme: &Theme) {
    let Some((attr, dlg)) = st.mask_dialog.as_mut() else { return };
    let Some(result) = dlg.show(ui.ctx(), names, theme) else { return };
    if let Some(value) = result {
        let spec = attributes::field(attr).expect("mask field");
        // Ohne Bits entfällt die Navmesh-Maske, beim Kollisionsfilter ist 0 ein eigener Wert
        let value = if value == 0 && names.is_none() { FieldValue::Unset } else { FieldValue::Hex(value) };
        set_attr(map, node, attr, spec.format(&value));
    }
    st.mask_dialog = None;
}

fn camera_number(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, field: CameraField) {
    let mut value = field.read(map, node);
    let different = mixed(map, node, &value, |n| field.read(map, n));
    ui.label(i18n::tr(field.label)).on_hover_text(format!("{} – {}", field.min, field.max));
    let ev = numeric_edit(ui, ui.id().with(field.name), &mut value, different, field.speed, 0, 6);
    ev.apply(map, i18n::tr(field.label), |map| {
        if value.is_finite() {
            set_attr(map, node, field.name, Some(value.to_string()));
        }
    });
    ui.end_row();
}

fn camera_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId) {
    grid(ui, "attr-camera", |ui| {
        ui.spacing_mut().interact_size.x = 120.0;
        for field in [FOV, NEAR, FAR] {
            camera_number(ui, map, node, field);
        }
        ui.label(t!("Orthographic"));
        let ortho = |n| map.document().get_raw(n, "orthographic") == Some("true");
        let mut enabled = ortho(node);
        let different = mixed(map, node, &enabled, ortho);
        if ui.add(egui::Checkbox::new(&mut enabled, "").indeterminate(different)).changed() {
            set_attr(map, node, "orthographic", enabled.then(|| "true".into()));
        }
        ui.end_row();
        camera_number(ui, map, node, HEIGHT);
    });
    if NEAR.read(map, node) >= FAR.read(map, node) {
        ui.colored_label(ui.visuals().warn_fg_color, t!("Far clip must be larger than near clip."));
    }
}

fn form_tab(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    if map.kind(node) != NodeKind::Shape {
        ui.label(RichText::new(t!("Only for shapes")).color(theme.text_weak.c()));
        return;
    }
    let shape_id = map.attr(node, "shapeId").unwrap_or_default();
    let instances = match &st.instances {
        Some((s, n, c)) if *s == shape_id && *n == map.node_count() => *c,
        _ => {
            let c = map.nodes().iter().filter(|&&n| map.document().get_raw(n, "shapeId") == Some(shape_id.as_str())).count();
            st.instances = Some((shape_id.clone(), map.node_count(), c));
            c
        }
    };
    // Shape-Daten kopieren (das Grid braucht `map` veränderlich)
    struct MeshInfo {
        cpu: bool,
        tangents: bool,
        draw_calls: usize,
        sphere: Option<[f32; 4]>,
        vtx_compression: Option<f32>,
    }
    let entity = shape_id.trim().parse::<u32>().ok().and_then(|id| map.shape_entity(id));
    let geometry = entity.and_then(|e| e.name()).map_or(t!("shapeId {shape_id} (not loaded)"), |n| format!("{n}  (shapeId {shape_id})"));
    let mesh = entity.and_then(|e| e.as_mesh()).map(|m| MeshInfo {
        cpu: m.options & shapes::opt::CPU_MESH != 0,
        tangents: m.options & shapes::opt::TANGENTS != 0,
        draw_calls: m.subsets.len().max(1),
        sphere: m.bounding_sphere,
        vtx_compression: m.vtx_compression,
    });
    let spline = entity.and_then(|e| e.as_spline()).map(|s| {
        let world = map.world_matrix(node).unwrap_or_default();
        let len = scene::spline::Curve::of(s, |p| world.transform_point3(p)).length();
        (s.kind == shapes::SplineKind::Cubic, s.is_closed(), s.points.len(), len)
    });
    let skin = map.attr(node, "skinBindNodeIds");
    let bones: Vec<String> = skin.as_deref().map(|s| s.split_ascii_whitespace().map(str::to_string).collect()).unwrap_or_default();
    let materials = map.attr(node, "materialIds").map_or(0, |m| i3dxml::id_list(&m).count());
    let yes = |b: bool| if b { t!("Yes") } else { t!("No") };
    grid(ui, "attr-form", |ui| {
        readonly(ui, t!("Geometry"), geometry, theme);
        if let Some((cubic, closed, points, len)) = spline {
            readonly(ui, t!("Spline type"), if cubic { t!("Cubic") } else { t!("Linear") }, theme);
            readonly(ui, t!("Spline closed"), yes(closed), theme);
            readonly(ui, t!("Spline points"), points.to_string(), theme);
            readonly(ui, t!("Spline length"), format!("{len:.2} m"), theme);
        }
        surface_rows(ui, st.surface_cv, map, node, theme);
        readonly(ui, t!("Instances"), instances.to_string(), theme);
        readonly(ui, t!("Skinning"), yes(skin.is_some()), theme);
        if skin.is_some() {
            readonly(ui, "Root Bone Id [H]", bones.first().cloned().unwrap_or_else(|| "–".into()), theme);
            readonly(ui, t!("Bones"), bones.len().to_string(), theme);
        }
        for name in ["castsShadows", "receiveShadows", "nonRenderable", "distanceBlending", "renderedInViewports", "occluder", "terrainDecal"] {
            field_row(ui, map, node, name);
        }
        if let Some(m) = &mesh {
            readonly(ui, t!("CPU Mesh"), yes(m.cpu), theme);
            readonly(ui, t!("Tangents"), yes(m.tangents), theme);
        }
        for name in ["doubleSided", "materialHolder"] {
            field_row(ui, map, node, name);
        }
        nav_mesh_mask_row(ui, st, map, node);
        field_row(ui, map, node, "decalLayer");
        readonly(ui, t!("Materials"), materials.to_string(), theme);
        if let Some(m) = &mesh {
            readonly(ui, t!("Draw Calls"), m.draw_calls.to_string(), theme);
            if let Some(bs) = m.sphere {
                readonly(ui, t!("BV Radius"), scene::math::fmt_g(bs[3]), theme);
                readonly(ui, "BV center X", scene::math::fmt_g(bs[0]), theme);
                readonly(ui, "BV center Y", scene::math::fmt_g(bs[1]), theme);
                readonly(ui, "BV center Z", scene::math::fmt_g(bs[2]), theme);
            }
            readonly(ui, t!("Vertex compression range"), m.vtx_compression.map_or("–".into(), scene::math::fmt_g), theme);
        }
    });
    if st.mask_dialog.as_ref().is_some_and(|d| d.0 == NAV_MESH_MASK) {
        mask_dialog(ui, st, map, node, None, theme);
    }
}

fn nav_mesh_tab(ui: &mut egui::Ui, map: &MapDocument, node: NodeId, theme: &Theme) {
    let Some(mesh) = map.navmesh(node).filter(|m| !m.polys.is_empty()) else {
        ui.label(t!("Empty: this navigation mesh has no polygons."));
        ui.label(RichText::new(t!("Recalculate it under Create → Navigation mesh… with “Refresh”.")).small().color(theme.text_weak.c()));
        return;
    };
    grid(ui, "attr-navmesh", |ui| {
        readonly(ui, t!("Vertices"), mesh.vertices.len().to_string(), theme);
        readonly(ui, t!("Nodes (polygons)"), mesh.polys.len().to_string(), theme);
        readonly(ui, t!("Grid cell size (m)"), scene::math::fmt_g(mesh.cell_size), theme);
        readonly(ui, t!("Grid cell height (m)"), scene::math::fmt_g(mesh.cell_height), theme);
        readonly(ui, t!("Area (m²)"), format!("{:.1}", scene::navmesh::area(mesh)), theme);
    });
}

/// Kontrollpunkte einer Spline-Oberfläche; Spalten und Zeilen beziehen sich auf den im Viewport gewählten Punkt.
fn surface_rows(ui: &mut egui::Ui, cv: Option<Cv>, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    use scene::spline_surface::{Axis, MIN_POINTS};
    let Some((u, v)) = map.spline_surface(node).map(|s| (s.num_u, s.num_v)) else { return };
    readonly(ui, t!("Control points (U × V)"), format!("{u} × {v}"), theme);
    let cv = crate::surface_overlay::valid(map, cv).filter(|c| c.node == node);
    for (axis, count, label, keys) in [(Axis::U, u, t!("Column (U)"), [t!("Ins"), t!("Del")]), (Axis::V, v, t!("Row (V)"), [t!("Shift+Ins"), t!("Shift+Del")])] {
        ui.label(label);
        ui.horizontal(|ui| {
            for (insert, text, key) in [(true, t!("Insert"), keys[0]), (false, t!("Delete"), keys[1])] {
                let why = if cv.is_none() { t!("Click a control point in the viewport first") } else { t!("At least three points per direction") };
                let enabled = cv.is_some() && (insert || count > MIN_POINTS);
                let tip = if insert { t!("Halfway after the chosen point ({key})") } else { t!("With the chosen point ({key})") };
                if ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(tip).on_disabled_hover_text(why).clicked() {
                    crate::surface_overlay::edit_line(map, cv.expect("aktiv nur mit Punkt"), axis, insert);
                }
            }
        });
        ui.end_row();
    }
}

/// Auswahlfeld für ein Attribut, das die i3d als Nummer speichert.
fn number_choice(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, name: &str, label: &str, options: [&str; 3]) {
    ui.label(label).on_hover_text(t!("XML: {name}"));
    let value = |n: NodeId| map.document().get_raw(n, name).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
    let current = value(node);
    let mixed = mixed(map, node, &current, value);
    let mut selected = (!mixed).then_some(current);
    let text = selected.map_or(t!("Mixed"), |i| options.get(i).copied().unwrap_or("?"));
    egui::ComboBox::from_id_salt(("choice", name)).width(120.0).selected_text(text).show_ui(ui, |ui| {
        for (i, o) in options.into_iter().enumerate() {
            ui.selectable_value(&mut selected, Some(i), o);
        }
    });
    if let Some(i) = selected.filter(|&i| mixed || i != current) {
        set_attr(map, node, name, Some(i.to_string()));
    }
    ui.end_row();
}

fn height_manipulator_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    let file = crate::height_manipulator::file(map, node).map(|f| (f.filename.clone(), f.path.clone()));
    let heights = crate::height_manipulator::height_map(map, node);
    grid(ui, "attr-height-manipulator", |ui| {
        ui.spacing_mut().interact_size.x = 90.0;
        readonly(ui, t!("Height map"), file.as_ref().map_or("–", |f| f.0.as_str()), theme);
        ui.label("");
        if ui.button(t!("Load file…")).clicked() {
            let mut d = crate::file_dialog::FileDialog::new().add_filter(t!("Height map (PNG, 16-bit grayscale)"), &["png"]).set_title(t!("Choose height map"));
            let current = file.as_ref().and_then(|f| f.1.parent()).filter(|p| p.is_dir()).map(|p| p.to_path_buf());
            if let Some(dir) = current.or_else(|| Some(map.path()?.parent()?.to_path_buf())) {
                d = crate::file_dialog::with_dir(d, &dir);
            }
            if let Some(p) = d.pick_file() {
                edit_each(map, node, t!("Height map"), |map, n| map.set_height_map(n, &p));
            }
        }
        ui.end_row();
        let problem = match &heights {
            None => Some(t!("File is missing or not a readable image")),
            Some(h) if !h.valid => Some(t!("Not a PNG with 16-bit grayscale: the GIANTS Editor deletes the manipulator when loading")),
            Some(_) => None,
        };
        if let Some(problem) = problem {
            ui.label("");
            ui.label(RichText::new(problem).color(theme.error.c()));
            ui.end_row();
        }
        number_choice(ui, map, node, "type", t!("Type"), [t!("Stamp"), t!("Noise"), t!("Smooth")]);
        number_choice(ui, map, node, "mode", t!("Mode"), [t!("Minimum"), t!("Maximum"), t!("Replace")]);
        for f in attributes::fields_for(attributes::Tab::HeightManipulator, NodeKind::HeightManipulator) {
            field_row(ui, map, node, f.name);
        }
    });
    section(ui, t!("Size"), theme);
    let Some(heights) = heights else {
        ui.label(RichText::new(t!("Known only with a readable height map")).small().color(theme.text_weak.c()));
        return;
    };
    // 1 Pixel ist bei Skalierung 1 ein Meter breit
    let base = [heights.size[0] as f32, heights.max, heights.size[1] as f32];
    let scale = map.local_transform(node).scale;
    let nodes = edit_nodes(map, &node).into_owned();
    let mut ev = DragEvents::default();
    let mut axes = [None; 9];
    grid(ui, "attr-height-size", |ui| {
        for (i, label) in ["X (m)", "Y (m)", "Z (m)"].into_iter().enumerate() {
            ui.label(label).on_hover_text(t!("Changes the scale: one pixel of the height map is one meter wide at scale 1"));
            let mut size = f64::from(base[i] * scale[i]);
            let mixed = nodes.iter().any(|&n| map.local_transform(n).scale[i] != scale[i]);
            ui.add_enabled_ui(base[i] > 0.0, |ui| {
                let e = numeric_edit(ui, ui.id().with(("size", i)), &mut size, mixed, 0.5, 1, 3);
                ev.started |= e.started;
                ev.changed |= e.changed;
                ev.stopped |= e.stopped;
                let value = size as f32 / base[i];
                axes[6 + i] = (e.changed && value.is_finite() && value != 0.0).then_some(value);
            });
            ui.end_row();
        }
    });
    apply_transform_edit(map, node, axes, ev);
}

const NAV_MESH_MASK: &str = "buildNavMeshMask";

fn nav_mesh_mask_row(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId) {
    let Some(spec) = attributes::field(NAV_MESH_MASK) else { return };
    field_label(ui, spec);
    let cur = map.field_value(node, spec);
    let mixed = mixed(map, node, &cur, |n| map.field_value(n, spec));
    ui.horizontal(|ui| {
        let value = if let FieldValue::Hex(v) = cur { v } else { 0 };
        hex_field(ui, map, node, spec, cur, mixed);
        if ui.button("…").on_hover_text(t!("Set bits individually")).clicked() {
            st.mask_dialog = Some((spec.name, MaskDialog::nav_mesh(value)));
        }
    });
    ui.end_row();
}

fn light_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, (near, distance): (f32, f32)) {
    grid(ui, "attr-light", |ui| {
        ui.spacing_mut().interact_size.x = 90.0;
        for f in attributes::fields_for(attributes::Tab::Light, NodeKind::Light) {
            field_row(ui, map, node, f.name);
            if f.name == "shadowMapSplitDistancesParameter" && map.attr(node, "type").as_deref() == Some("directional") {
                let number = |name| map.attr(node, name).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite());
                let requested = number("numShadowMapSplits").unwrap_or(1.) as usize;
                let count = requested.clamp(1, render::shadow::CASCADES);
                let far = distance.min(number("shadowFarDistance").unwrap_or(1000.)).max(near + 1.);
                let lambda = number(f.name).unwrap_or(0.9).clamp(0., 1.);
                let splits = render::shadow::cascade_splits(near.max(0.05), far, count, lambda);
                ui.label(t!("Cascades in the viewport"));
                ui.vertical(|ui| {
                    for (i,d) in splits[1..].iter().enumerate() {
                        ui.label(t!("{} · up to {:.1} m", i+1, d));
                    }
                    if requested > count { ui.weak(t!("At most four cascades in the preview")); }
                });
                ui.end_row();
            }
        }
    });
}

fn visibility_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    grid(ui, "attr-vis", |ui| {
        ui.label(t!("Use parent")).on_hover_text(t!("[H] on = no own condition attributes; turning it on removes them"));
        let mut p = map.uses_parent_visibility_condition(node);
        let different = mixed(map, node, &p, |n| map.uses_parent_visibility_condition(n));
        p &= !different;
        if ui.add(egui::Checkbox::new(&mut p, "").indeterminate(different)).changed() && p {
            edit_each(map, node, t!("Visibility condition"), |map, n| map.clear_visibility_condition(n));
        }
        ui.end_row();
        for name in attributes::VISIBILITY_CONDITION_ATTRS {
            field_row(ui, map, node, name);
        }
    });
    ui.label(RichText::new(t!("Empty field = not set (attribute is removed). Masks are hexadecimal.")).small().color(theme.text_weak.c()));
}

fn user_tab(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    let nodes = edit_nodes(map, &node);
    if nodes.iter().any(|&n| map.node_id_attr(n).is_none()) {
        ui.label(RichText::new(t!("User attributes need a nodeId for every selected node.")).color(theme.text_weak.c()));
        return;
    }
    struct UserRow {
        kind: String,
        value: String,
        count: usize,
        mixed_kind: bool,
        mixed_value: bool,
    }
    let count = nodes.len();
    let mut attrs = BTreeMap::new();
    for of_node in map.user_attributes_of(&nodes) {
        for a in of_node {
            let row = attrs.entry(a.name).or_insert_with(|| UserRow {
                kind: a.kind.clone(),
                value: a.value.clone(),
                count: 0,
                mixed_kind: false,
                mixed_value: false,
            });
            row.count += 1;
            row.mixed_kind |= row.kind != a.kind;
            row.mixed_value |= row.value != a.value;
        }
    }
    egui::Grid::new("attr-user").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new("Name").strong());
        ui.label(RichText::new(t!("Type")).strong());
        ui.label(RichText::new(t!("Value")).strong());
        ui.end_row();
        for (name, a) in &attrs {
            ui.label(RichText::new(name).monospace());
            let mut kind = (!a.mixed_kind && a.count == count).then(|| a.kind.clone());
            let before = kind.clone();
            egui::ComboBox::from_id_salt(("utype", node, name)).selected_text(kind.as_deref().unwrap_or(t!("Mixed"))).show_ui(ui, |ui| {
                for t in USER_ATTR_TYPES {
                    ui.selectable_value(&mut kind, Some(t.to_string()), *t);
                }
            });
            if let Some(kind) = kind.as_ref().filter(|_| kind != before) {
                edit_user_attribute(map, node, name, |old| Some((kind.clone(), old.map_or(&a.value, |o| &o.value).clone())));
            }
            if let Some(v) = edit_text(ui, ui.id().with(("uval", node, name)), &a.value, 200.0, t!("Mixed"), a.mixed_value || a.count != count) {
                edit_user_attribute(map, node, name, |old| Some((old.map_or(&a.kind, |o| &o.kind).clone(), v.clone())));
            }
            if ui.small_button(icons::X).on_hover_text(t!("Remove user attribute")).clicked() {
                edit_user_attribute(map, node, name, |_| None);
            }
            ui.end_row();
        }
        ui.add(egui::TextEdit::singleline(&mut st.new_user_name).hint_text("Name").desired_width(120.0));
        let t = st.new_user_type.min(USER_ATTR_TYPES.len() - 1);
        egui::ComboBox::from_id_salt("utype-new").selected_text(USER_ATTR_TYPES[t]).show_ui(ui, |ui| {
            for (i, ty) in USER_ATTR_TYPES.iter().enumerate() {
                ui.selectable_value(&mut st.new_user_type, i, *ty);
            }
        });
        ui.add(egui::TextEdit::singleline(&mut st.new_user_value).hint_text(t!("Value")).desired_width(200.0));
        let name = st.new_user_name.trim().to_string();
        let ok = !name.is_empty() && !attrs.contains_key(&name);
        if ui.add_enabled(ok, egui::Button::new(icons::PLUS).small()).on_hover_text(t!("Add user attribute")).clicked() {
            let value = std::mem::take(&mut st.new_user_value);
            edit_user_attribute(map, node, &name, |_| Some((USER_ATTR_TYPES[t].into(), value.clone())));
            st.new_user_name.clear();
        }
        ui.end_row();
    });
}

fn raw_xml(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, open: bool) {
    let multiple = edit_nodes(map, &node).len() > 1;
    let title = if multiple { t!("XML (raw)").to_string() } else { t!("XML (raw) – {} attributes", map.attrs(node).len()) };
    egui::CollapsingHeader::new(title).id_salt("xml-raw").default_open(open).show(ui, |ui| {
        let name_w = 130.0;
        let w = (ui.available_width() - name_w - 40.0).max(80.0);
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        for n in std::iter::once(&node).chain(edit_nodes(map, &node).iter().filter(|&&n| n != node)) {
            for (key, _) in map.document().attrs(*n) {
                if seen.insert(key) {
                    keys.push(key.to_string());
                }
            }
        }
        for k in keys {
            let value = map.attr(node, &k);
            let different = mixed(map, node, &value, |n| map.attr(n, &k));
            ui.horizontal(|ui| {
                ui.add_sized([name_w, ui.spacing().interact_size.y], egui::Label::new(RichText::new(&k).monospace()).truncate());
                if multiple && k == "nodeId" {
                    ui.label(RichText::new(t!("Individual IDs")).weak());
                    return;
                }
                if let Some(nv) = edit_text(ui, ui.id().with(("xml", node, &k)), value.as_deref().unwrap_or_default(), w, t!("Mixed"), different) {
                    set_attr(map, node, &k, Some(nv));
                }
                if ui.small_button(icons::X).on_hover_text(t!("Remove attribute")).clicked() {
                    set_attr(map, node, &k, None);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.new_name).hint_text("Name").desired_width(name_w));
            ui.add(egui::TextEdit::singleline(&mut st.new_value).hint_text(t!("Value")).desired_width(w));
            let name = st.new_name.trim();
            let valid = is_xml_name(name) && (!multiple || name != "nodeId");
            if ui.add_enabled(valid, egui::Button::new(icons::PLUS).small()).on_hover_text(t!("Set attribute")).clicked() {
                set_attr(map, node, name, Some(std::mem::take(&mut st.new_value)));
                st.new_name.clear();
            }
        });
    });
}

fn is_xml_name(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|ch| ch.is_ascii_alphanumeric() || "_-.:".contains(ch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::{doc, XML};
    use scene::glam::Vec3;

    #[test]
    fn camera_scale_is_locked_and_new_camera_uses_clip_defaults() {
        let mut map = doc(r#"<i3D><Scene/></i3D>"#);
        let cam = map.set_persp_camera(Vec3::ZERO, Vec3::ZERO).unwrap();
        let mut axes = [None; 9];
        axes[6] = Some(3.0);
        apply_transform_edit(&mut map, cam, axes, DragEvents { changed: true, ..Default::default() });
        assert_eq!(map.local_transform(cam).scale, Vec3::ONE);
        assert_eq!(map.attr(cam, "farClip").as_deref(), Some("1000"));
        set_attr(&mut map, cam, "nearClip", Some("0".into()));
        set_attr(&mut map, cam, "farClip", Some("99999".into()));
        set_attr(&mut map, cam, "fov", Some("181".into()));
        set_attr(&mut map, cam, "orthographicHeight", Some("0,5".into()));
        assert_eq!(map.attr(cam, "nearClip").as_deref(), Some("0.01"));
        assert_eq!(map.attr(cam, "farClip").as_deref(), Some("65535"));
        assert_eq!(map.attr(cam, "fov").as_deref(), Some("180"));
        assert_eq!(map.attr(cam, "orthographicHeight").as_deref(), Some("1"));
    }

    #[test]
    fn one_undo_step_per_drag() {
        let mut map = doc(XML);
        let a = map.find_by_name("a").unwrap();
        let mut axes = [None; 9];
        let start = DragEvents { started: true, changed: true, stopped: false };
        let mid = DragEvents { changed: true, ..Default::default() };
        let stop = DragEvents { stopped: true, ..Default::default() };
        axes[0] = Some(1.0);
        apply_transform_edit(&mut map, a, axes, start);
        for x in 2..10 {
            axes[0] = Some(x as f32);
            apply_transform_edit(&mut map, a, axes, mid);
        }
        apply_transform_edit(&mut map, a, axes, stop);
        assert_eq!(map.local_transform(a).translation, Vec3::new(9.0, 0.0, 0.0));
        // Tastatureingabe: eigener Schritt
        axes[4] = Some(45.0);
        apply_transform_edit(&mut map, a, axes, mid);
        assert!(map.undo());
        assert_eq!(map.local_transform(a).rotation_deg.y, 0.0);
        assert_eq!(map.undo_label(), Some("Transform"));
        assert!(map.undo());
        assert_eq!(map.local_transform(a).translation, Vec3::ZERO, "ganzer Drag in einem Schritt");
        assert!(!map.can_undo());
        assert!(!map.is_modified());
    }

    #[test]
    fn multi_edit_aligns_only_the_edited_axis_and_is_undoable() {
        let mut map = doc(r#"<i3D><Scene>
            <TransformGroup name="a" nodeId="1" translation="1 2 3" clipDistance="50"/>
            <Shape name="b" nodeId="2" translation="4 5 6" clipDistance="90"/>
        </Scene></i3D>"#);
        let a = map.find_by_name("a").unwrap();
        let b = map.find_by_name("b").unwrap();
        map.selection.set([a, b]);
        let before = map.document().write();
        let mut axes = [None; 9];
        axes[0] = Some(4.0); // Der Wert des primären Knotens wird für beide übernommen.
        let edit = DragEvents { changed: true, ..Default::default() };
        apply_transform_edit(&mut map, b, axes, edit);
        assert_eq!(map.local_transform(a).translation, Vec3::new(4.0, 2.0, 3.0));
        assert_eq!(map.local_transform(b).translation, Vec3::new(4.0, 5.0, 6.0));
        let spec = attributes::field("clipDistance").unwrap();
        apply_field_edit(&mut map, b, spec, FieldValue::Num(80.0), edit);
        assert_eq!(map.attr(a, spec.name).as_deref(), Some("80"));
        assert_eq!(map.attr(b, spec.name).as_deref(), Some("80"));
        assert!(map.undo() && map.undo());
        assert_eq!(map.document().write(), before);
        assert!(!map.can_undo());
    }

    #[test]
    fn field_drag_is_one_undo_step_and_default_removes() {
        let mut map = doc(XML);
        let a = map.find_by_name("a").unwrap();
        let spec = attributes::field("clipDistance").unwrap();
        let start = DragEvents { started: true, changed: true, stopped: false };
        let mid = DragEvents { changed: true, ..Default::default() };
        let stop = DragEvents { stopped: true, ..Default::default() };
        apply_field_edit(&mut map, a, spec, FieldValue::Num(500.0), start);
        apply_field_edit(&mut map, a, spec, FieldValue::Num(400.0), mid);
        apply_field_edit(&mut map, a, spec, FieldValue::Num(400.0), stop);
        assert_eq!(map.attr(a, "clipDistance").as_deref(), Some("400"));
        apply_field_edit(&mut map, a, spec, FieldValue::Num(1_000_000.0), mid);
        assert_eq!(map.attr(a, "clipDistance"), None, "Standard → Attribut entfernt");
        assert!(map.undo() && map.undo());
        assert!(!map.can_undo());
    }

    #[test]
    fn double_sided_checkbox_reaches_render_sync() {
        // Panel-Änderung (Command) → ChangeSet → Instanz-Update ohne Neuaufbau
        let mut map = doc(XML);
        let t = crate::render_sync::tests::table();
        let mut rs = crate::render_sync::RenderSync::extract(&map, &t);
        map.take_changes();
        let a = map.find_by_name("a").unwrap();
        let c = map.field_command(a, attributes::field("doubleSided").unwrap(), &FieldValue::Bool(true));
        map.execute(c).unwrap();
        let ch = map.take_changes();
        let up = rs.apply_changes(&map, &ch);
        assert!(!up.rebuild && rs.instances[0].double_sided);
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

#[cfg(test)]
mod light_tab_tests {
    use super::{visible_tab, AttrTab, NodeKind};

    #[test]
    fn lights_show_the_light_tab_instead_of_form() {
        assert_eq!(visible_tab(AttrTab::Form, Some(NodeKind::Light), false), AttrTab::Light);
        assert_eq!(visible_tab(AttrTab::Light, None, false), AttrTab::Transform);
        assert_eq!(visible_tab(AttrTab::Light, Some(NodeKind::Light), false), AttrTab::Light);
        assert_eq!(visible_tab(AttrTab::Form, Some(NodeKind::Camera), false), AttrTab::Camera);
        assert_eq!(visible_tab(AttrTab::Form, None, false), AttrTab::Form);
        assert_eq!(visible_tab(AttrTab::Form, Some(NodeKind::NavigationMesh), false), AttrTab::NavMesh);
        assert_eq!(visible_tab(AttrTab::NavMesh, Some(NodeKind::Shape), false), AttrTab::Transform);
    }
}

#[cfg(test)]
mod rigid_body_tests {
    use super::*;
    use crate::render_sync::tests::doc;

    #[test]
    fn rigid_tab_only_for_rigid_bodies() {
        assert_eq!(visible_tab(AttrTab::RigidBody, None, false), AttrTab::Transform);
        assert_eq!(visible_tab(AttrTab::RigidBody, None, true), AttrTab::RigidBody);
    }

    #[test]
    fn rigid_tab_edits_all_selected_rigid_bodies_only() {
        let mut map = doc(r#"<i3D><Scene>
            <Shape name="a" nodeId="1" static="true"/>
            <Shape name="b" nodeId="2" dynamic="true"/>
            <Shape name="c" nodeId="3"/>
        </Scene></i3D>"#);
        let [a, b, c] = ["a", "b", "c"].map(|n| map.find_by_name(n).unwrap());
        map.selection.set([a, b, c]);
        let spec = attributes::field("density").unwrap();
        rigid_only(&mut map, a, |map| {
            apply_field_edit(map, a, spec, FieldValue::Num(0.2), DragEvents { changed: true, ..Default::default() });
            edit_each(map, a, "Collision filter", |map, n| map.set_collision_filter(n, 0x3e, 0xfffffbff));
        });
        for n in [a, b] {
            assert_eq!(map.attr(n, "density").as_deref(), Some("0.2"));
            assert_eq!(map.attr(n, "collisionFilterGroup").as_deref(), Some("0x3e"));
        }
        assert_eq!(map.attr(c, "density"), None, "kein Rigid Body → unverändert");
        assert_eq!(map.attr(c, "collisionFilterGroup"), None);
        assert!(map.undo() && map.undo());
        assert!(!map.can_undo(), "je ein Undo-Schritt für alle");
    }

    #[test]
    fn bit_labels_like_ge() {
        let f = CollisionFlags::builtin();
        assert_eq!(bit_label(&f, 3), "3: GROUND_TIP_BLOCKING");
        assert_eq!(bit_label(&f, 7), "7");
        assert_eq!(bit_label(&f, 31), "31: WATER");
    }
}
