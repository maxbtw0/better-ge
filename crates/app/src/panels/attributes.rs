//! Attribute des primär ausgewählten Nodes, aufgebaut wie im GE: Tabs **Transform | Form | Sichtbarkeit
//! Bedingungen | Benutzerattribute** (Felder siehe `scene::attributes`, Zuordnung in `docs/format/i3d-scene.md`).
//! Die rohen XML-Attribute bleiben als einklappbarer Bereich „XML (roh)“ erhalten. Alle Änderungen laufen über
//! Commands (ein Undo-Schritt pro Drag bzw. Eingabe); Standardwerte entfernen das Attribut wie im GE.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::attributes::{self, fmt_hex, FieldKind, FieldSpec, FieldValue, USER_ATTR_TYPES};
use scene::{Command, MapDocument, NodeId, NodeKind, RigidBody, Transform};

use crate::references::{RefLibrary, RefState};
use crate::scene_model::kind_icon;
use crate::theme::Theme;

/// Tab des Attribute-Panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttrTab {
    #[default]
    Transform,
    Form,
    Visibility,
    User,
}

impl AttrTab {
    const ALL: [AttrTab; 4] = [AttrTab::Transform, AttrTab::Form, AttrTab::Visibility, AttrTab::User];

    fn label(self) -> &'static str {
        match self {
            AttrTab::Transform => "Transform",
            AttrTab::Form => "Form",
            AttrTab::Visibility => "Sichtbarkeit Bedingungen",
            AttrTab::User => "Benutzerattribute",
        }
    }
}

#[derive(Default)]
pub struct AttributesState {
    pub tab: AttrTab,
    new_name: String,
    new_value: String,
    new_user_name: String,
    new_user_type: usize,
    new_user_value: String,
    /// (shapeId, Knotenanzahl) → Anzahl Shapes mit dieser shapeId.
    instances: Option<(String, usize, usize)>,
}

fn run<T>(r: Result<T, scene::SceneError>) {
    if let Err(e) = r {
        tracing::error!("{e}");
    }
}

/// Einzeiliges Textfeld, das erst bei Enter/Fokusverlust einen Wert liefert (Esc verwirft).
pub fn commit_edit(ui: &mut egui::Ui, id: egui::Id, current: &str, width: f32) -> Option<String> {
    commit_edit_hint(ui, id, current, width, "")
}

fn commit_edit_hint(ui: &mut egui::Ui, id: egui::Id, current: &str, width: f32, hint: &str) -> Option<String> {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut buf = if focused { ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.to_string()) } else { current.to_string() };
    let r = ui.add(egui::TextEdit::singleline(&mut buf).id(id).hint_text(hint).desired_width(width));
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

pub fn ui(ui: &mut egui::Ui, st: &mut AttributesState, map: Option<&mut MapDocument>, refs: Option<&RefLibrary>, theme: &Theme) {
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
    ui.horizontal(|ui| {
        ui.label(RichText::new(kind_icon(map.kind(node))).size(theme.font_size + 4.0));
        let name = map.name(node);
        ui.label(RichText::new(if name.is_empty() { "–".to_string() } else { name }).strong().size(theme.font_size + 2.0));
        ui.label(RichText::new(map.tag(node)).color(theme.text_weak.c()));
        if map.selection.len() > 1 {
            ui.label(RichText::new(format!("(+{} weitere)", map.selection.len() - 1)).color(theme.text_weak.c()));
        }
    });
    if is_node && map.kind(node) == NodeKind::ReferenceNode {
        reference_info(ui, map, node, refs, theme);
    }
    if is_node {
        ui.horizontal_wrapped(|ui| {
            for t in AttrTab::ALL {
                ui.selectable_value(&mut st.tab, t, t.label());
            }
        });
        ui.separator();
    }
    egui::ScrollArea::vertical().id_salt("attributes").auto_shrink([false, false]).show(ui, |ui| {
        if is_node {
            match st.tab {
                AttrTab::Transform => transform_tab(ui, map, node, theme),
                AttrTab::Form => form_tab(ui, st, map, node, theme),
                AttrTab::Visibility => visibility_tab(ui, map, node, theme),
                AttrTab::User => user_tab(ui, st, map, node, theme),
            }
            ui.add_space(6.0);
        }
        raw_xml(ui, st, map, node, !is_node);
    });
}

// ------------------------------------------------------------------ Referenz

/// Zustand der Referenzdatei eines ReferenceNode als Text (für Panel und Tests).
pub fn reference_status(map: &MapDocument, node: NodeId, refs: Option<&RefLibrary>) -> (String, String) {
    let Some(f) = map.reference_file(node) else {
        return ("–".into(), "kein gültiges referenceId/<File>".into());
    };
    let state = match refs.and_then(|r| r.node_file(map, node).map(|i| (r, i))) {
        None => "nicht angefordert".to_string(),
        Some((r, i)) => match &r.files()[i].state {
            RefState::Pending => "lädt …".to_string(),
            RefState::Missing => "Datei fehlt".to_string(),
            RefState::Failed(e) => format!("Fehler: {e}"),
            RefState::Loaded(l) => {
                let inst = r.flat(i).len();
                format!("geladen – {} Nodes, {} Meshes, {} Instanzen (inkl. verschachtelter), {} Dreiecke", l.node_count, l.meshes, inst, l.triangles)
            }
        },
    };
    (f.filename.clone(), state)
}

fn reference_info(ui: &mut egui::Ui, map: &MapDocument, node: NodeId, refs: Option<&RefLibrary>, theme: &Theme) {
    let (file, state) = reference_status(map, node, refs);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{} Referenz", icons::LINK)).strong());
            ui.label(RichText::new(&file).monospace());
        });
        if let Some(f) = map.reference_file(node) {
            ui.label(RichText::new(f.path.display().to_string()).small().color(theme.text_weak.c()));
        }
        ui.label(RichText::new(state).color(theme.text_weak.c()));
        ui.label(
            RichText::new("Inhalt nur lesend (wird beim Speichern nicht verändert); Transform/Sichtbarkeit wirken auf alle Instanzen.")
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
    format!("XML: {} {}", spec.name, if spec.verified { "[V]" } else { "[H] Name/Standard unbestätigt" })
}

fn readonly(ui: &mut egui::Ui, label: &str, value: impl Into<String>, theme: &Theme) {
    ui.label(RichText::new(label).color(theme.text_weak.c()));
    ui.add(egui::Label::new(RichText::new(value.into()).monospace().color(theme.text_weak.c())).selectable(true));
    ui.end_row();
}

fn field_label(ui: &mut egui::Ui, spec: &FieldSpec) {
    ui.label(spec.label).on_hover_text(tip(spec));
}

/// Zeile für ein einfaches Feld (Checkbox, Zahl, Hex, Text).
fn field_row(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, name: &str) {
    let Some(spec) = attributes::field(name) else { return };
    field_label(ui, spec);
    let id = ui.id().with(("field", node, spec.name));
    let cur = map.field_value(node, spec);
    match spec.kind {
        FieldKind::Bool { .. } => {
            let mut v = cur == FieldValue::Bool(true);
            if ui.checkbox(&mut v, "").on_hover_text(tip(spec)).changed() {
                let c = map.field_command(node, spec, &FieldValue::Bool(v));
                run(map.execute(c));
            }
        }
        FieldKind::Num { default: Some(_), int } => {
            let FieldValue::Num(mut v) = cur else { return };
            let r = ui.add(egui::DragValue::new(&mut v).speed(if int { 0.1 } else { 1.0 }).max_decimals(if int { 0 } else { 4 }));
            let ev = DragEvents { started: r.drag_started(), changed: r.changed(), stopped: r.drag_stopped() };
            apply_field_edit(map, node, spec, FieldValue::Num(v), ev);
        }
        FieldKind::Num { default: None, int } => {
            let text = match cur {
                FieldValue::Num(v) if int => format!("{}", v as i64),
                FieldValue::Num(v) => scene::math::fmt_g(v as f32),
                _ => String::new(),
            };
            if let Some(nv) = commit_edit_hint(ui, id, &text, 120.0, "–") {
                let t = nv.trim();
                let val = if t.is_empty() { Some(FieldValue::Unset) } else { t.parse::<f64>().ok().map(FieldValue::Num) };
                match val {
                    Some(v) => run(map.execute(map.field_command(node, spec, &v))),
                    None => tracing::warn!("{}: keine Zahl: {t:?}", spec.label),
                }
            }
        }
        FieldKind::Hex => {
            let text = match cur {
                FieldValue::Hex(v) => fmt_hex(v),
                _ => String::new(),
            };
            if let Some(nv) = commit_edit_hint(ui, id, &text, 120.0, "Standard") {
                let t = nv.trim();
                let val = if t.is_empty() {
                    Some(FieldValue::Unset)
                } else {
                    // Eingabe immer hexadezimal (mit oder ohne 0x)
                    let h = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
                    u32::from_str_radix(h, 16).ok().map(FieldValue::Hex)
                };
                match val {
                    Some(v) => run(map.execute(map.field_command(node, spec, &v))),
                    None => tracing::warn!("{}: kein Hex-Wert: {t:?}", spec.label),
                }
            }
        }
        FieldKind::Text => {
            let text = match cur {
                FieldValue::Text(t) => t,
                _ => String::new(),
            };
            if let Some(nv) = commit_edit_hint(ui, id, &text, 160.0, "–") {
                run(map.execute(map.field_command(node, spec, &FieldValue::Text(nv))));
            }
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

/// Wie [`apply_transform_edit`] für ein Attributfeld (Standardwert entfernt das Attribut).
pub fn apply_field_edit(map: &mut MapDocument, node: NodeId, spec: &FieldSpec, v: FieldValue, ev: DragEvents) {
    if ev.started {
        map.begin_transaction(spec.label);
    }
    if ev.changed {
        let c = map.field_command(node, spec, &v);
        run(map.execute(c));
    }
    if ev.stopped {
        map.commit_transaction();
    }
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

fn section(ui: &mut egui::Ui, title: &str, theme: &Theme) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().color(theme.text_weak.c()));
}

// ------------------------------------------------------------------ Tabs

fn transform_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    let kind = map.kind(node);
    grid(ui, "attr-t-head", |ui| {
        ui.label("Name");
        let name = map.name(node);
        if let Some(v) = commit_edit(ui, ui.id().with(("name", node)), &name, 200.0) {
            run(map.execute(Command::Rename { node, name: v }));
        }
        ui.end_row();
        readonly(ui, "ID", map.node_id_attr(node).map_or("–".into(), |v| v.to_string()), theme);
        readonly(ui, "Index Pfad", map.index_path(node).unwrap_or_default(), theme);
        field_row(ui, map, node, "lockedgroup");
    });
    ui.add_space(4.0);
    egui::Grid::new("attr-transform").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
        let t = map.local_transform(node);
        let mut nt = t;
        let mut ev = DragEvents::default();
        vec3_row(ui, "Verschieben", &mut nt.translation, 0.1, theme, &mut ev);
        vec3_row(ui, "Rotation", &mut nt.rotation_deg, 1.0, theme, &mut ev);
        vec3_row(ui, "Skalierung", &mut nt.scale, 0.01, theme, &mut ev);
        apply_transform_edit(map, node, nt, ev);
    });
    ui.add_space(4.0);
    grid(ui, "attr-t-body", |ui| {
        ui.label("Sichtbarkeit");
        ui.horizontal(|ui| {
            let mut vis = map.own_visibility(node);
            if ui.checkbox(&mut vis, "").changed() {
                run(map.execute(Command::SetVisibility { node, visible: vis }));
            }
            if vis && !map.is_visible(node) {
                ui.label(RichText::new("(Vorfahr ausgeblendet)").color(theme.text_weak.c()));
            }
        });
        ui.end_row();
        for name in ["clipDistance", "minClipDistance", "objectMask", "debugMarkerType", "debugMarkerColor"] {
            field_row(ui, map, node, name);
        }
        if matches!(kind, NodeKind::TransformGroup | NodeKind::Shape) {
            field_row(ui, map, node, "lodDistance");
            ui.label("Rigid Body").on_hover_text("XML: static / dynamic / kinematic [V]");
            let cur = map.rigid_body(node);
            let mut sel = cur;
            egui::ComboBox::from_id_salt(("rigid", node)).selected_text(cur.label()).show_ui(ui, |ui| {
                for rb in RigidBody::ALL {
                    ui.selectable_value(&mut sel, rb, rb.label());
                }
            });
            if sel != cur {
                run(map.set_rigid_body(node, sel));
            }
            ui.end_row();
            if map.rigid_body(node) != RigidBody::None {
                for name in ["compound", "compoundChild"] {
                    let mut v = map.attr(node, name).as_deref() == Some("true");
                    ui.label(if name == "compound" { "  Compound" } else { "  Compound Child" }).on_hover_text(format!("XML: {name} [V]"));
                    if ui.checkbox(&mut v, "").changed() {
                        run(map.execute(Command::SetAttribute { node, name: name.into(), value: v.then(|| "true".into()) }));
                    }
                    ui.end_row();
                }
            }
            field_row(ui, map, node, "joint");
        }
    });
    section(ui, "Kombinierte Werte", theme);
    let c = map.combined_values(node);
    grid(ui, "attr-t-combined", |ui| {
        readonly(ui, "Clipdistanz", scene::math::fmt_g(c.clip_distance as f32), theme);
        readonly(ui, "Min Clip Distanz", scene::math::fmt_g(c.min_clip_distance as f32), theme);
        readonly(ui, "Objekt Maske (Hex)", c.object_mask.map_or("Standard".into(), fmt_hex), theme);
    });
    ui.label(RichText::new("[H] Minimum/Maximum/UND entlang der Vorfahren; nur Anzeige (Viewport nutzt eigene Werte, T6)").small().color(theme.text_weak.c()));
}

fn form_tab(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    if map.kind(node) != NodeKind::Shape {
        ui.label(RichText::new("Nur für Shapes").color(theme.text_weak.c()));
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
    let geometry = entity.and_then(|e| e.name()).map_or(format!("shapeId {shape_id} (nicht geladen)"), |n| format!("{n}  (shapeId {shape_id})"));
    let mesh = entity.and_then(|e| e.as_mesh()).map(|m| MeshInfo {
        cpu: m.options & shapes::opt::CPU_MESH != 0,
        tangents: m.options & shapes::opt::TANGENTS != 0,
        draw_calls: m.subsets.len().max(1),
        sphere: m.bounding_sphere,
        vtx_compression: m.vtx_compression,
    });
    let spline = entity.and_then(|e| e.as_spline()).map(|s| (s.kind == shapes::SplineKind::Cubic, s.is_closed()));
    let skin = map.attr(node, "skinBindNodeIds");
    let bones: Vec<String> = skin.as_deref().map(|s| s.split_ascii_whitespace().map(str::to_string).collect()).unwrap_or_default();
    let materials = map.attr(node, "materialIds").map_or(0, |m| m.split(',').filter(|p| !p.trim().is_empty()).count());
    let yes = |b: bool| if b { "Ja" } else { "Nein" };
    grid(ui, "attr-form", |ui| {
        readonly(ui, "Geometrie", geometry, theme);
        if let Some((cubic, closed)) = spline {
            readonly(ui, "Spline Typ", if cubic { "Kubisch" } else { "Linear" }, theme);
            readonly(ui, "Spline Geschlossen", yes(closed), theme);
        }
        readonly(ui, "Instanzen", instances.to_string(), theme);
        readonly(ui, "Skinning", yes(skin.is_some()), theme);
        if skin.is_some() {
            readonly(ui, "Root Bone Id [H]", bones.first().cloned().unwrap_or_else(|| "–".into()), theme);
            readonly(ui, "Bones", bones.len().to_string(), theme);
        }
        for name in ["castsShadows", "receiveShadows", "nonRenderable", "distanceBlending", "renderedInViewports", "occluder", "terrainDecal"] {
            field_row(ui, map, node, name);
        }
        if let Some(m) = &mesh {
            readonly(ui, "CPU Mesh", yes(m.cpu), theme);
            readonly(ui, "Tangents", yes(m.tangents), theme);
        }
        for name in ["doubleSided", "materialHolder", "buildNavMeshMask", "decalLayer"] {
            field_row(ui, map, node, name);
        }
        readonly(ui, "Materialien", materials.to_string(), theme);
        if let Some(m) = &mesh {
            readonly(ui, "Draw Calls", m.draw_calls.to_string(), theme);
            if let Some(bs) = m.sphere {
                readonly(ui, "BV Radius", scene::math::fmt_g(bs[3]), theme);
                readonly(ui, "BV center X", scene::math::fmt_g(bs[0]), theme);
                readonly(ui, "BV center Y", scene::math::fmt_g(bs[1]), theme);
                readonly(ui, "BV center Z", scene::math::fmt_g(bs[2]), theme);
            }
            readonly(ui, "Vertex Kompressionsbereich", m.vtx_compression.map_or("–".into(), scene::math::fmt_g), theme);
        }
    });
}

fn visibility_tab(ui: &mut egui::Ui, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    grid(ui, "attr-vis", |ui| {
        ui.label("Parent verwenden").on_hover_text("[H] an = keine eigenen Bedingungsattribute; Einschalten entfernt sie");
        let mut p = map.uses_parent_visibility_condition(node);
        if ui.checkbox(&mut p, "").changed() && p {
            run(map.clear_visibility_condition(node));
        }
        ui.end_row();
        for name in [
            "minuteOfDayStart",
            "minuteOfDayEnd",
            "dayOfYearStart",
            "dayOfYearEnd",
            "weatherRequiredMask",
            "weatherPreventMask",
            "viewerSpacialityRequiredMask",
            "viewerSpacialityPreventMask",
            "renderInvisible",
            "visibleShaderParameter",
        ] {
            field_row(ui, map, node, name);
        }
    });
    ui.label(RichText::new("Leeres Feld = nicht gesetzt (Attribut wird entfernt). Masken hexadezimal.").small().color(theme.text_weak.c()));
}

fn user_tab(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, theme: &Theme) {
    if map.node_id_attr(node).is_none() {
        ui.label(RichText::new("Node ohne nodeId – keine Benutzerattribute möglich").color(theme.text_weak.c()));
        return;
    }
    let attrs = map.user_attributes(node);
    egui::Grid::new("attr-user").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new("Name").strong());
        ui.label(RichText::new("Typ").strong());
        ui.label(RichText::new("Wert").strong());
        ui.end_row();
        for a in &attrs {
            ui.label(RichText::new(&a.name).monospace());
            let mut kind = a.kind.clone();
            egui::ComboBox::from_id_salt(("utype", node, &a.name)).selected_text(&kind).show_ui(ui, |ui| {
                for t in USER_ATTR_TYPES {
                    ui.selectable_value(&mut kind, t.to_string(), *t);
                }
            });
            if kind != a.kind {
                run(map.set_user_attribute(node, &a.name, &kind, &a.value));
            }
            if let Some(v) = commit_edit(ui, ui.id().with(("uval", node, &a.name)), &a.value, 200.0) {
                run(map.set_user_attribute(node, &a.name, &a.kind, &v));
            }
            if ui.small_button(icons::X).on_hover_text("Benutzerattribut entfernen").clicked() {
                run(map.remove_user_attribute(node, &a.name));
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
        ui.add(egui::TextEdit::singleline(&mut st.new_user_value).hint_text("Wert").desired_width(200.0));
        let name = st.new_user_name.trim().to_string();
        let ok = !name.is_empty() && !attrs.iter().any(|a| a.name == name);
        if ui.add_enabled(ok, egui::Button::new(icons::PLUS).small()).on_hover_text("Benutzerattribut hinzufügen").clicked() {
            run(map.set_user_attribute(node, &name, USER_ATTR_TYPES[t], &std::mem::take(&mut st.new_user_value)));
            st.new_user_name.clear();
        }
        ui.end_row();
    });
}

fn raw_xml(ui: &mut egui::Ui, st: &mut AttributesState, map: &mut MapDocument, node: NodeId, open: bool) {
    egui::CollapsingHeader::new(format!("XML (roh) – {} Attribute", map.attrs(node).len())).id_salt("xml-raw").default_open(open).show(ui, |ui| {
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
