//! Placeable Toolkit (Fenster → Gebäude): Gebäude-XML zur offenen i3d, Animated Objects (Keyframes aufnehmen,
//! Trigger, Sounds, im Editor abspielen), Areas (Clear/Level/Indoor/… aus der Auswahl) und Füllstände
//! (Vorschau). Logik in `scene::placeable`, hier nur UI. Plan: `docs/plans/placeable-toolkit.md`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_phosphor::regular as icons;
use render::glam::{Vec3, Vec4Swizzles};
use scene::placeable::animated::{self, AnimatedObject, Capture, ClipSource, CONTROL_TEXTS, SOUND_KINDS, SOUND_TEMPLATES};
use scene::placeable::areas::{self, AreaKind};
use scene::placeable::fill::{self, FillKind, FillPlane};
use scene::placeable::heap::{self, FillLook, HeapParams};
use scene::placeable::markers::{marker_file, MARKER_ICONS};
use scene::placeable::triggers::{Trigger, TriggerKind};
use scene::placeable::{find_placeable_xml, i3d_reference, PlaceableXml, XmlSource};
use scene::{Command, MapDocument, NodeId, PreviewOwner, SceneError, Transform};

use super::widgets::{self, Message};
use super::{OpenMap, PanelRequest};
use crate::heap_preview::HeapRequest;
use crate::placeable_overlay::PlaceableViewState;
use crate::theme::Theme;

/// UI-Zustand des Fensters.
#[derive(Default)]
pub struct PlaceableToolkitState {
    message: Message,
    /// Zeit-Cursor (0..1) je Animated Object (XML-Element).
    cursor: HashMap<NodeId, f32>,
    /// Animated Object, dessen Pose im Viewport gezeigt wird.
    preview: Option<NodeId>,
    /// Im letzten Bild lief eine Vorschau dieses Fensters.
    previewing: bool,
    /// Fremde i3ds für `<clip>`, solange die Vorschau läuft.
    clip_sources: HashMap<PathBuf, Result<ClipSource, String>>,
    /// Warum ein `<clip>` nicht abgespielt wird (Animated Object, Position).
    clip_errors: HashMap<(NodeId, usize), String>,
    play: Option<Playback>,
    /// Sichtbarkeit beim Keyframe-Setzen mit aufnehmen.
    record_visibility: bool,
    /// Füllgrad-Vorschau je Füllebene (XML-Element).
    fill: HashMap<NodeId, f32>,
    /// Gewählter FillType je Haufen (XML-Element).
    heap_type: HashMap<NodeId, String>,
    /// FillTypes des Basegames mit Textur, beim ersten Haufen gelesen.
    looks: Option<Vec<FillLook>>,
    /// Bearbeitungsfelder (saveId, Sound-Templates), solange sie den Fokus haben.
    edits: HashMap<(NodeId, &'static str), String>,
}

#[derive(Clone, Copy)]
struct Playback {
    obj: NodeId,
    to: f32,
}

impl PlaceableToolkitState {
    /// Abspielen und Vorschau beenden (Fenster geschlossen).
    pub fn stop(&mut self) {
        self.play = None;
        self.preview = None;
        self.fill.clear();
    }
}

fn section(ui: &mut egui::Ui, id: &str, title: String, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    widgets::section(ui, ("placeable_toolkit", id), title, open, add);
}

/// Genau ein ausgewählter Node.
fn selected_one(map: &MapDocument) -> Option<NodeId> {
    match map.selection.nodes() {
        [n] => Some(*n),
        _ => None,
    }
}

/// Anzeigename eines XML-Verweises (Mapping-ID → Node-Name, sonst Verweis mit Warnzeichen).
fn ref_label(map: &MapDocument, x: &PlaceableXml, r: &str) -> (String, Option<NodeId>) {
    match x.node(map, r) {
        Some(n) => {
            let name = map.name(n);
            (if name == r { name } else { format!("{r} ({name})") }, Some(n))
        }
        None => (format!("{} {r}", icons::WARNING), None),
    }
}

/// Klickbarer Node-Verweis (wählt den Node aus, Doppelklick fokussiert).
fn node_link(ui: &mut egui::Ui, o: &mut OpenMap, r: &str, requests: &mut Vec<PanelRequest>) {
    node_link_w(ui, o, r, requests, f32::INFINITY);
}

/// Wie [`node_link`], höchstens `max_w` breit.
pub(super) fn node_link_w(ui: &mut egui::Ui, o: &mut OpenMap, r: &str, requests: &mut Vec<PanelRequest>, max_w: f32) {
    let w = ui.available_width().min(max_w).max(0.0);
    ui.scope(|ui| {
        ui.set_max_width(w);
        node_link_inner(ui, o, r, requests);
    });
}

fn node_link_inner(ui: &mut egui::Ui, o: &mut OpenMap, r: &str, requests: &mut Vec<PanelRequest>) {
    let Some(x) = o.map.placeable() else { return };
    let (label, node) = ref_label(&o.map, x, r);
    let sel = node.is_some_and(|n| o.map.selection.contains(n));
    // gekürzt statt breiter (lange Node-Namen würden sonst die ganze Spalte verbreitern)
    let text = if sel { RichText::new(label).strong().color(ui.visuals().selection.stroke.color) } else { RichText::new(label) };
    let resp = ui.add(egui::Label::new(text).truncate().sense(Sense::click()));
    let resp = match node {
        Some(_) => resp.on_hover_text(t!("Click: select · double-click: fly to")),
        None => resp.on_hover_text(t!("Reference cannot be matched to a node of the i3d")),
    };
    if let Some(n) = node {
        if resp.clicked() {
            o.map.selection.set([n]);
        }
        if resp.double_clicked() {
            o.map.selection.set([n]);
            requests.push(PanelRequest::FocusSelection);
        }
    }
}

pub fn ui(
    ui: &mut egui::Ui,
    st: &mut PlaceableToolkitState,
    view: &mut PlaceableViewState,
    open: Option<&mut OpenMap>,
    theme: &Theme,
    requests: &mut Vec<PanelRequest>,
    gizmo_active: bool,
) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new(t!("No I3D loaded")).weak()));
        return;
    };
    if !o.placeable_searched {
        o.placeable_searched = true;
        auto_find(st, o);
    }
    header(ui, st, o, theme);
    ui.separator();
    if o.map.placeable().is_none() {
        ui.add_space(6.0);
        ui.label(RichText::new(t!("Without a building XML, animated objects, areas and fill levels are not available.")).weak());
        update_preview(ui, st, view, o, gizmo_active);
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        section(ui, "animated", t!("{} Animated objects", icons::DOOR_OPEN), true, |ui| animated_section(ui, st, o, theme, requests));
        section(ui, "areas", t!("{} Areas", icons::BOUNDING_BOX), true, |ui| areas_section(ui, st, view, o, theme, requests));
        section(ui, "triggers", t!("{} Triggers", icons::CURSOR_CLICK), false, |ui| triggers_section(ui, view, o, requests));
        section(ui, "markers", t!("{} Trigger symbols (markers)", icons::MAP_PIN), true, |ui| markers_section(ui, st, view, o, requests));
        section(ui, "fill", t!("{} Fill levels", icons::DROP_HALF), false, |ui| fill_section(ui, st, view, o, requests));
        section(ui, "lights", t!("{} Lights", icons::LIGHTBULB), false, |ui| {
            super::placeable_lights::ui(ui, &mut view.lights, &mut st.message, o, theme, requests);
        });
    });
    update_preview(ui, st, view, o, gizmo_active);
}

// ------------------------------------------------------------------------------------------------ XML-Kopf

fn auto_find(st: &mut PlaceableToolkitState, o: &mut OpenMap) {
    let Some(i3d) = o.map.path().map(Path::to_path_buf) else { return };
    if let Some((xml, source)) = find_placeable_xml(&i3d) {
        let r = o.map.open_placeable(&xml, source);
        st.message.report(t!("Building XML"), r, |_| t!("{} assigned ({})", file_name(&xml), source.label()));
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn header(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, theme: &Theme) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(t!("{} Building XML", icons::FILE_CODE)).strong());
        match o.map.placeable() {
            Some(x) => {
                let name = file_name(&x.path);
                ui.label(RichText::new(name).monospace()).on_hover_text(x.path.display().to_string());
                if x.is_dirty() {
                    ui.label(RichText::new("●").color(theme.warn.c())).on_hover_text(t!("Unsaved changes – saved with Ctrl+S"));
                }
            }
            None => {
                ui.label(RichText::new(t!("none found")).color(theme.warn.c()));
            }
        }
    });
    if let Some(x) = o.map.placeable() {
        let mut info = x.source.label().to_string();
        if let Some(t) = x.placeable_type() {
            info.push_str(&format!(" · type = {t}"));
        }
        if let Some(f) = x.i3d_filename() {
            info.push_str(&format!(" · i3d = {f}"));
        }
        ui.add(egui::Label::new(RichText::new(info).weak().small()).truncate());
    }
    ui.horizontal_wrapped(|ui| {
        let dir = o.map.path().and_then(Path::parent).map(Path::to_path_buf);
        if ui.button(t!("{} Choose…", icons::FOLDER_OPEN)).on_hover_text(t!("Assign placeable XML (building XML) manually")).clicked() {
            let mut d = crate::file_dialog::FileDialog::new().add_filter("XML", &["xml"]).set_title(t!("Choose building XML"));
            if let Some(dir) = &dir {
                d = crate::file_dialog::with_dir(d, dir);
            }
            if let Some(p) = d.pick_file() {
                let r = o.map.open_placeable(&p, XmlSource::User);
                st.message.report(t!("Building XML"), r, |_| t!("{} assigned", file_name(&p)));
                st.stop();
            }
        }
        if ui.button(t!("{} New…", icons::FILE_PLUS)).on_hover_text(t!("Create a new, empty placeable XML (written with Ctrl+S)")).clicked() {
            if let Some(i3d) = o.map.path().map(Path::to_path_buf) {
                let mut d = crate::file_dialog::FileDialog::new().add_filter("XML", &["xml"]).set_title(t!("New building XML"));
                if let Some(dir) = &dir {
                    d = crate::file_dialog::with_dir(d, dir);
                }
                d = d.set_file_name(format!("{}.xml", i3d.file_stem().unwrap_or_default().to_string_lossy()));
                if let Some(p) = d.save_file() {
                    o.map.set_placeable(Some(PlaceableXml::new_empty(&p, &i3d_reference(&i3d))));
                    st.message.0 = Some((true, t!("{} created – Ctrl+S writes the file", file_name(&p))));
                    st.stop();
                }
            } else {
                st.message.0 = Some((false, t!("The i3d must be saved first").into()));
            }
        }
        if ui.button(t!("{} Search", icons::MAGNIFYING_GLASS)).on_hover_text(t!("Search automatically: XML in the folder of the i3d (reference or similar name), otherwise modDesc.xml")).clicked() {
            let before = o.map.placeable().map(|x| x.path.clone());
            auto_find(st, o);
            if o.map.placeable().map(|x| x.path.clone()) == before && st.message.0.as_ref().is_none_or(|m| m.0) {
                st.message.0 = Some((before.is_some(), match before {
                    Some(_) => t!("No other building XML found").into(),
                    None => t!("No matching building XML found – please choose or create one").into(),
                }));
            }
            st.stop();
        }
    });
    st.message.show(ui, theme);
}

// ---------------------------------------------------------------------------------------- Animated Objects

/// Ein Wert-Widget als ein Undo-Schritt pro Zieh-Vorgang.
fn tx_edit(o: &mut OpenMap, resp: &egui::Response, label: &str, apply: impl FnOnce(&mut MapDocument) -> Result<(), SceneError>) -> Option<SceneError> {
    let mut err = None;
    crate::panels::attributes::DragEvents::of(resp).apply(&mut o.map, label, |map| err = apply(map).err());
    err
}

fn animated_section(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let objs = o.map.placeable().map(|x| animated::animated_objects(x.doc())).unwrap_or_default();
    let sel = selected_one(&o.map);
    ui.horizontal_wrapped(|ui| {
        let r = ui
            .add_enabled(sel.is_some(), egui::Button::new(t!("{} New animated object", icons::PLUS_CIRCLE)))
            .on_hover_text(t!("From the selected node (e.g. the gate): saveId = name, duration 2 s, control “Open/close door”"))
            .on_disabled_hover_text(t!("First select the object (e.g. the gate) in the scenegraph"));
        if r.clicked() {
            if let Some(n) = sel {
                let name = o.map.name(n);
                let r = o.map.edit_placeable(t!("New animated object"), |x, _| {
                    let id = x.unique_save_id(&name);
                    x.add_animated_object(&id, 2.0).map(|el| (el, id))
                });
                if let Ok((el, _)) = &r {
                    st.cursor.insert(*el, 0.0);
                    st.preview = Some(*el);
                }
                st.message.report(t!("Animated object"), r, |(_, id)| t!("“{id}” created – now select a part and set a keyframe at 0 %"));
            }
        }
        ui.checkbox(&mut st.record_visibility, t!("Record visibility")).on_hover_text(t!("Keyframes also store visibility (e.g. occluders that disappear when opening)"));
    });
    if objs.is_empty() {
        ui.label(RichText::new(t!("No animated objects yet.")).weak());
        return;
    }
    for obj in &objs {
        animated_object(ui, st, o, obj, theme, requests);
    }
}

fn animated_object(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: &AnimatedObject, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let title = t!("{} {}  ·  {} parts  ·  {} s", icons::DOOR_OPEN, obj.save_id, obj.parts.len(), scene::math::fmt_g(obj.duration));
    let active = st.preview == Some(obj.el);
    egui::Frame::group(ui.style()).inner_margin(6.0).stroke(Stroke::new(if active { 1.5 } else { 1.0 }, if active { theme.accent.c() } else { ui.visuals().widgets.noninteractive.bg_stroke.color })).show(ui, |ui| {
        let id = ui.make_persistent_id(("ao", obj.el));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
            .show_header(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&title).strong()).truncate()).on_hover_text(&title);
            })
            .body(|ui| {
            // saveId + Dauer
            egui::Grid::new(("ao_head", obj.el)).num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new("saveId").weak());
                ui.horizontal(|ui| {
                    let key = (obj.el, "saveId");
                    let mut text = st.edits.get(&key).cloned().unwrap_or_else(|| obj.save_id.clone());
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(160.0));
                    if r.has_focus() {
                        st.edits.insert(key, text.clone());
                    }
                    if r.lost_focus() {
                        st.edits.remove(&key);
                        if text.trim() != obj.save_id && !text.trim().is_empty() {
                            let el = obj.el;
                            let r = o.map.edit_placeable("saveId", |x, _| x.set_attr(el, "saveId", Some(text.trim())));
                            st.message.report("saveId", r, |_| t!("saveId = {}", text.trim()));
                        }
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t!("Duration")).weak());
                ui.horizontal(|ui| {
                    let mut d = obj.duration;
                    let r = ui
                        .add(egui::DragValue::new(&mut d).range(0.05..=120.0).speed(0.05).suffix(" s").max_decimals(2))
                        .on_hover_text(t!("Total duration; keyframe times are shares (0–100 %) of it"));
                    let el = obj.el;
                    if let Some(e) = tx_edit(o, &r, t!("Duration"), |m| m.edit_placeable(t!("Duration"), |x, _| x.set_duration(el, d))) {
                        st.message.0 = Some((false, e.to_string()));
                    }
                });
                ui.end_row();
            });
            ui.add_space(4.0);
            timeline(ui, st, o, obj, theme);
            transport(ui, st, obj);
            ui.add_space(2.0);
            keyframe_row(ui, st, o, obj);
            ui.add_space(4.0);
            parts(ui, st, o, obj, theme, requests);
            if !obj.clips.is_empty() {
                for (i, c) in obj.clips.iter().enumerate() {
                    let file = if c.filename.is_empty() { t!("own i3d") } else { &c.filename };
                    let text = t!("{} Clip “{}” on {} ({file})", icons::FILM_STRIP, c.name, c.root_node);
                    ui.add(egui::Label::new(RichText::new(&text).weak().small()).truncate()).on_hover_text(&text);
                    if let Some(e) = st.clip_errors.get(&(obj.el, i)) {
                        ui.add(egui::Label::new(RichText::new(format!("{} {e}", icons::WARNING)).color(theme.warn.c()).small()).truncate()).on_hover_text(e);
                    }
                }
            }
            ui.add_space(4.0);
            controls(ui, st, o, obj, requests);
            sounds(ui, st, o, obj, requests);
            ui.add_space(4.0);
            if ui.button(t!("{} Delete animated object", icons::TRASH)).on_hover_text(t!("Removes the entry from the XML (nodes and i3dMappings stay)")).clicked() {
                let el = obj.el;
                let r = o.map.edit_placeable(t!("Delete animated object"), |x, _| x.remove(el));
                if st.preview == Some(el) {
                    st.preview = None;
                    st.play = None;
                }
                st.message.report(t!("Animated object"), r, |_| t!("“{}” deleted", obj.save_id));
            }
        });
    });
    ui.add_space(4.0);
}

const ROW_H: f32 = 14.0;
/// Breite der Beschriftungsspalte (Trigger, Sounds).
const LABEL_W: f32 = 96.0;

fn timeline(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: &AnimatedObject, theme: &Theme) {
    let rows = obj.parts.len().max(1);
    let width = ui.available_width().max(120.0);
    let height = 18.0 + ROW_H * rows as f32;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let inner = Rect::from_min_max(rect.min + Vec2::new(8.0, 0.0), rect.max - Vec2::new(8.0, 0.0));
    let x_of = |t: f32| inner.left() + t.clamp(0.0, 1.0) * inner.width();
    let vis = ui.visuals();
    p.rect_filled(rect, 3.0, vis.extreme_bg_color);
    for i in 0..=4 {
        let x = x_of(i as f32 / 4.0);
        p.line_segment([Pos2::new(x, rect.top() + 12.0), Pos2::new(x, rect.bottom())], Stroke::new(1.0, vis.widgets.noninteractive.bg_stroke.color));
        p.text(Pos2::new(x, rect.top() + 1.0), egui::Align2::CENTER_TOP, format!("{}", i * 25), egui::FontId::proportional(9.0), vis.weak_text_color());
    }
    let selected_nodes: Vec<NodeId> = o.map.selection.nodes().to_vec();
    let x = o.map.placeable();
    let scale = obj.time_scale();
    for (row, part) in obj.parts.iter().enumerate() {
        let y = rect.top() + 18.0 + ROW_H * (row as f32 + 0.5);
        let node = x.and_then(|x| x.node(&o.map, &part.node));
        let sel = node.is_some_and(|n| selected_nodes.contains(&n));
        let color = if sel { theme.accent_text() } else { vis.text_color() };
        if let (Some(a), Some(b)) = (part.keys.first(), part.keys.last()) {
            p.line_segment([Pos2::new(x_of(a.time / scale), y), Pos2::new(x_of(b.time / scale), y)], Stroke::new(2.0, color.gamma_multiply(0.4)));
        }
        for k in &part.keys {
            let c = Pos2::new(x_of(k.time / scale), y);
            let d = 4.5;
            p.add(egui::Shape::convex_polygon(vec![c + Vec2::new(0.0, -d), c + Vec2::new(d, 0.0), c + Vec2::new(0.0, d), c + Vec2::new(-d, 0.0)], color, Stroke::NONE));
        }
    }
    let cursor = st.cursor.get(&obj.el).copied().unwrap_or(0.0);
    let cx = x_of(cursor);
    p.line_segment([Pos2::new(cx, rect.top()), Pos2::new(cx, rect.bottom())], Stroke::new(2.0, theme.accent.c()));
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() {
            let t = ((pos.x - inner.left()) / inner.width()).clamp(0.0, 1.0);
            // nahe an einem Keyframe einrasten
            let snap = obj.key_times().into_iter().find(|&k| (x_of(k) - pos.x).abs() < 5.0);
            st.cursor.insert(obj.el, snap.unwrap_or(t));
            st.preview = Some(obj.el);
            st.play = None;
        }
    }
    resp.on_hover_text(t!("Click/drag: choose point in time (shows the pose in the viewport) · snaps to keyframes"));
}

fn transport(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, obj: &AnimatedObject) {
    let cursor = st.cursor.get(&obj.el).copied().unwrap_or(0.0);
    let playing = st.play.is_some_and(|p| p.obj == obj.el);
    ui.horizontal_wrapped(|ui| {
        if ui.button(icons::SKIP_BACK).on_hover_text(t!("To 0 % (closed)")).clicked() {
            st.cursor.insert(obj.el, 0.0);
            st.preview = Some(obj.el);
            st.play = None;
        }
        if ui.button(t!("{} Close", icons::REWIND)).on_hover_text(t!("Play backwards to 0 %")).clicked() {
            st.play = Some(Playback { obj: obj.el, to: 0.0 });
            st.preview = Some(obj.el);
        }
        if playing {
            if ui.button(t!("{} Pause", icons::PAUSE)).clicked() {
                st.play = None;
            }
        } else if ui.button(t!("{} Open", icons::PLAY)).on_hover_text(t!("Play from the time cursor to 100 %, as in the game")).clicked() {
            if cursor >= 0.999 {
                st.cursor.insert(obj.el, 0.0);
            }
            st.play = Some(Playback { obj: obj.el, to: 1.0 });
            st.preview = Some(obj.el);
        }
        if ui.button(icons::SKIP_FORWARD).on_hover_text(t!("To 100 % (open)")).clicked() {
            st.cursor.insert(obj.el, 1.0);
            st.preview = Some(obj.el);
            st.play = None;
        }
        let mut pct = cursor * 100.0;
        if ui.add(egui::DragValue::new(&mut pct).range(0.0..=100.0).speed(0.5).suffix(" %").max_decimals(1)).changed() {
            st.cursor.insert(obj.el, pct / 100.0);
            st.preview = Some(obj.el);
            st.play = None;
        }
        ui.label(RichText::new(format!("= {:.2} s", cursor * obj.duration)).weak());
        if st.preview == Some(obj.el) && ui.button(t!("{} End preview", icons::STOP)).on_hover_text(t!("Show the nodes as they are in the i3d again")).clicked() {
            st.preview = None;
            st.play = None;
        }
    });
}

fn keyframe_row(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: &AnimatedObject) {
    let cursor = st.cursor.get(&obj.el).copied().unwrap_or(0.0);
    let sel = selected_one(&o.map);
    ui.horizontal_wrapped(|ui| {
        let r = ui
            .add_enabled(sel.is_some(), egui::Button::new(RichText::new(t!("{} Set keyframe at {:.0} %", icons::DIAMOND, cursor * 100.0)).strong()))
            .on_hover_text(t!("Records rotation and translation of the selected node (new part if needed). Afterwards the node is at 0 % again – the i3d stays in its initial state."))
            .on_disabled_hover_text(t!("Select a part (e.g. one side of the gate)"));
        if r.clicked() {
            if let Some(n) = sel {
                set_keyframe(st, o, obj.el, n, cursor, obj.time_scale());
            }
        }
        if let Some(n) = sel {
            ui.label(RichText::new(t!("on “{}”", o.map.name(n))).weak());
        }
    });
}

/// Keyframe aufnehmen und den Node auf die Pose bei 0 % zurücksetzen (ein Undo-Schritt).
/// `time`: Anteil 0..1 der Animation, `scale`: größte Keyframe-Zeit des Objekts (XML-Zeit = time · scale).
fn set_keyframe(st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: NodeId, node: NodeId, time: f32, scale: f32) {
    o.map.clear_preview();
    st.play = None;
    let capture = Capture { transform: o.map.local_transform(node), visible: o.map.own_visibility(node) };
    let with_vis = st.record_visibility;
    o.map.begin_transaction(t!("Set keyframe"));
    let r = (|| {
        o.map.edit_placeable(t!("Set keyframe"), |x, map| x.set_key(map, obj, node, time * scale, capture, with_vis))?;
        // auf 0 % zurück
        let x = o.map.placeable().expect("XML");
        let objs = animated::animated_objects(x.doc());
        let Some(ao) = objs.iter().find(|a| a.el == obj) else { return Ok(()) };
        let pose = animated::poses(&o.map, x, ao, 0.0).into_iter().find(|p| p.0 == node);
        if let Some((n, t, vis)) = pose {
            if !same_transform(&t, &o.map.local_transform(n)) {
                o.map.execute(Command::SetTransform { node: n, transform: t })?;
            }
            if vis != o.map.own_visibility(n) {
                o.map.execute(Command::SetVisibility { node: n, visible: vis })?;
            }
        }
        Ok::<_, SceneError>(())
    })();
    match r {
        Ok(()) => {
            o.map.commit_transaction();
            let name = o.map.name(node);
            st.message.0 = Some((true, t!("Keyframe {:.0} % set on “{name}”", time * 100.0)));
            // nächster sinnvoller Zeitpunkt: nach dem Start das Ende
            if time < 0.001 {
                st.cursor.insert(obj, 1.0);
            }
            st.preview = None;
        }
        Err(e) => {
            o.map.cancel_transaction();
            st.message.0 = Some((false, t!("Keyframe: {e}")));
        }
    }
}

fn same_transform(a: &Transform, b: &Transform) -> bool {
    (a.translation - b.translation).abs().max_element() < 1e-4
        && (a.rotation_deg - b.rotation_deg).abs().max_element() < 1e-3
        && (a.scale - b.scale).abs().max_element() < 1e-5
}

fn fmt_v(v: Vec3) -> String {
    format!("{} {} {}", scene::math::fmt_g(round(v.x)), scene::math::fmt_g(round(v.y)), scene::math::fmt_g(round(v.z)))
}

fn round(v: f32) -> f32 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn parts(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: &AnimatedObject, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    if obj.parts.is_empty() {
        ui.label(RichText::new(t!("No parts yet – select a part and “Set keyframe”.")).weak());
        return;
    }
    for part in &obj.parts {
        let id = ui.make_persistent_id(("part", part.el));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| {
                ui.add(egui::Label::new(t!("{} {}  ({} Keyframes)", icons::CUBE, part.node, part.keys.len())).truncate());
            })
            .body(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Node")).weak());
                node_link(ui, o, &part.node, requests);
                if ui.small_button(icons::TRASH).on_hover_text(t!("Remove part with all keyframes")).clicked() {
                    let el = part.el;
                    let r = o.map.edit_placeable(t!("Remove part"), |x, _| x.remove(el));
                    st.message.report(t!("Part"), r, |_| t!("“{}” removed", part.node));
                }
            });
            egui::Grid::new(("keys", part.el)).striped(true).num_columns(6).spacing([8.0, 2.0]).show(ui, |ui| {
                for h in [t!("Time"), t!("Rotation"), t!("Translation"), t!("Visible"), "", ""] {
                    ui.label(RichText::new(h).weak().small());
                }
                ui.end_row();
                let scale = obj.time_scale();
                for k in &part.keys {
                    let mut pct = k.time / scale * 100.0;
                    let r = ui.add(egui::DragValue::new(&mut pct).range(0.0..=100.0).speed(0.5).suffix(" %").max_decimals(1));
                    let el = k.el;
                    if let Some(e) = tx_edit(o, &r, t!("Keyframe time"), |m| m.edit_placeable(t!("Keyframe time"), |x, _| x.set_key_time(el, pct / 100.0 * scale))) {
                        st.message.0 = Some((false, e.to_string()));
                    }
                    r.on_hover_text(t!("time = {} in the XML (largest keyframe = 100 %)", scene::math::fmt_g(k.time)));
                    ui.label(k.rotation.map_or_else(|| RichText::new("–").weak(), |v| RichText::new(fmt_v(v)).monospace()));
                    ui.label(k.translation.map_or_else(|| RichText::new("–").weak(), |v| RichText::new(fmt_v(v)).monospace()));
                    let vis_text = match k.visibility {
                        None => "–",
                        Some(true) => t!("on"),
                        Some(false) => t!("off"),
                    };
                    egui::ComboBox::from_id_salt(("vis", k.el)).width(48.0).selected_text(vis_text).show_ui(ui, |ui| {
                        for (label, v) in [("–", None), (t!("on"), Some(true)), (t!("off"), Some(false))] {
                            if ui.selectable_label(k.visibility == v, label).clicked() && k.visibility != v {
                                let r = o.map.edit_placeable(t!("Visibility"), |x, _| x.set_key_visibility(el, v));
                                st.message.report(t!("Visibility"), r, |_| t!("Keyframe visibility changed").into());
                            }
                        }
                    });
                    if ui.small_button(icons::CROSSHAIR).on_hover_text(t!("Time cursor to this keyframe")).clicked() {
                        st.cursor.insert(obj.el, (k.time / scale).min(1.0));
                        st.preview = Some(obj.el);
                        st.play = None;
                    }
                    if ui.small_button(RichText::new(icons::X).color(theme.error.c())).on_hover_text(t!("Delete keyframe")).clicked() {
                        let r = o.map.edit_placeable(t!("Delete keyframe"), |x, _| x.remove(el));
                        st.message.report(t!("Keyframe"), r, |_| t!("Keyframe deleted").into());
                    }
                    ui.end_row();
                }
            });
        });
    }
}

fn controls(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: &AnimatedObject, requests: &mut Vec<PanelRequest>) {
    let sel = selected_one(&o.map);
    ui.horizontal(|ui| {
        ui.add_sized([LABEL_W, ui.spacing().interact_size.y], egui::Label::new(RichText::new(t!("{} Triggers", icons::CURSOR_CLICK)).weak()))
            .on_hover_text(t!("triggerNode: player trigger in which the action is offered"));
        match &obj.controls.trigger {
            Some(t) => node_link(ui, o, t, requests),
            None => {
                ui.label(RichText::new("–").weak());
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W + ui.spacing().item_spacing.x);
        if ui.add_enabled(sel.is_some(), egui::Button::new(t!("From selection")).small()).on_disabled_hover_text(t!("Select trigger node")).clicked() {
            let el = obj.el;
            let r = o.map.edit_placeable(t!("Trigger"), |x, map| x.set_trigger(map, el, sel));
            st.message.report(t!("Trigger"), r, |_| t!("Trigger = {}", sel.map(|n| o.map.name(n)).unwrap_or_default()));
        }
        if obj.controls.trigger.is_some() && ui.small_button(icons::X).on_hover_text(t!("Remove trigger")).clicked() {
            let el = obj.el;
            let r = o.map.edit_placeable(t!("Trigger"), |x, map| x.set_trigger(map, el, None));
            st.message.report(t!("Trigger"), r, |_| t!("Trigger removed").into());
        }
    });
    ui.horizontal(|ui| {
        ui.add_sized([LABEL_W, ui.spacing().interact_size.y], egui::Label::new(RichText::new(t!("Action text")).weak())).on_hover_text(t!("posText/negText (l10n key)"));
        let current = (obj.controls.pos_text.clone().unwrap_or_default(), obj.controls.neg_text.clone().unwrap_or_default());
        let short = |s: &str| s.strip_prefix("action_").unwrap_or(s).to_string();
        let w = (ui.available_width() - 30.0).clamp(60.0, 200.0);
        egui::ComboBox::from_id_salt(("texts", obj.el)).width(w).truncate().selected_text(format!("{} / {}", short(&current.0), short(&current.1))).show_ui(ui, |ui| {
            for (pos, neg) in CONTROL_TEXTS {
                if ui.selectable_label(current.0 == *pos && current.1 == *neg, format!("{pos} / {neg}")).clicked() {
                    let el = obj.el;
                    let r = o.map.edit_placeable(t!("Action text"), |x, _| x.set_control_texts(el, pos, neg));
                    st.message.report(t!("Action text"), r, |_| format!("{pos} / {neg}"));
                }
            }
        });
    });
}

fn sounds(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, o: &mut OpenMap, obj: &AnimatedObject, requests: &mut Vec<PanelRequest>) {
    let sel = selected_one(&o.map);
    ui.label(RichText::new(t!("{} Sounds", icons::SPEAKER_HIGH)).weak());
    for (kind, label) in SOUND_KINDS {
        let label = i18n::tr(label);
        let s = obj.sounds.iter().find(|s| s.kind == *kind);
        let link = s.and_then(|s| s.link_node.as_deref()).and_then(|l| o.map.placeable()?.node(&o.map, l));
        let template = s.and_then(|s| s.template.clone());
        ui.horizontal(|ui| {
            ui.add_sized([LABEL_W, ui.spacing().interact_size.y], egui::Label::new(label).truncate());
            if ui.add_enabled(sel.is_some(), egui::Button::new(t!("Source")).small()).on_hover_text(t!("linkNode from the selection: node at which the sound is played")).clicked() {
                let el = obj.el;
                let t = template.clone().or_else(|| default_template(kind).map(str::to_string));
                let r = o.map.edit_placeable("Sound", |x, map| x.set_sound(map, el, kind, sel, t.as_deref()));
                st.message.report("Sound", r, |_| t!("{label}: source set"));
            }
            match s.and_then(|s| s.link_node.as_deref()) {
                Some(l) => node_link(ui, o, l, requests),
                None => {
                    ui.label(RichText::new("–").weak());
                }
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            let key = (obj.el, *kind);
            let mut text = st.edits.get(&key).cloned().unwrap_or_else(|| template.clone().unwrap_or_default());
            // Platz für ▾ und × lassen
            let w = (ui.available_width() - 76.0).clamp(40.0, 180.0);
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(w).hint_text(t!("Template")));
            if r.has_focus() {
                st.edits.insert(key, text.clone());
            }
            let mut chosen = None;
            if r.lost_focus() {
                st.edits.remove(&key);
                if Some(text.trim()) != template.as_deref() {
                    chosen = Some(text.trim().to_string());
                }
            }
            ui.menu_button(icons::CARET_DOWN, |ui| {
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for t in SOUND_TEMPLATES {
                        if ui.selectable_label(template.as_deref() == Some(*t), *t).clicked() {
                            chosen = Some(t.to_string());
                            ui.close();
                        }
                    }
                });
            })
            .response
            .on_hover_text(t!("Templates from the base game"));
            if let Some(t) = chosen {
                let el = obj.el;
                let r = o.map.edit_placeable("Sound", |x, map| x.set_sound(map, el, kind, link, Some(&t)));
                st.message.report("Sound", r, |_| format!("{label}: {t}"));
            }
            if s.is_some() && ui.small_button(icons::X).on_hover_text(t!("Remove sound")).clicked() {
                let el = obj.el;
                let r = o.map.edit_placeable("Sound", |x, map| x.set_sound(map, el, kind, None, None));
                st.message.report("Sound", r, |_| t!("{label} removed"));
            }
        });
    }
}

fn default_template(kind: &str) -> Option<&'static str> {
    match kind {
        "moving" => Some("woodDoorSqueaksSmall"),
        "posEnd" => Some("woodDoorOpen"),
        "negEnd" => Some("woodDoorCloseRandom"),
        _ => None,
    }
}

// ----------------------------------------------------------------------------------------------- Areas

/// Mittelpunkt (lokal zum gewählten Node) und Kantenlängen neuer Areas aus der Bounding-Sphere des Gebäudes.
fn area_size(o: &OpenMap, parent: NodeId) -> (Vec3, Vec3) {
    let mut root = parent;
    while let Some(p) = o.map.parent(root) {
        root = p;
    }
    let fallback = (Vec3::ZERO, Vec3::new(10.0, 4.0, 10.0));
    let (Some(s), Some(m)) = (o.sync.bounds_of(&o.map, &[root]), o.map.world_matrix(parent)) else { return fallback };
    if s.w <= 0.01 {
        return fallback;
    }
    let center = m.inverse().transform_point3(s.xyz());
    let side = (s.w * 1.2).max(1.0);
    (Vec3::new(center.x, 0.0, center.z), Vec3::new(side, (s.w).max(1.0), side))
}

fn areas_section(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, view: &mut PlaceableViewState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let sel = selected_one(&o.map);
    ui.checkbox(&mut view.show_areas, t!("Show in the viewport"));
    ui.label(RichText::new(t!("Select the parent group, then “+”: existing start/width/height TGs are used, otherwise new ones are created.")).weak().small());
    for kind in AreaKind::ALL {
        let list = o.map.placeable().map(|x| areas::areas(x.doc(), kind)).unwrap_or_default();
        let [r, g, b] = kind.color();
        ui.horizontal_wrapped(|ui| {
            let mut shown = !view.hidden.contains(&kind);
            if ui.checkbox(&mut shown, "").on_hover_text(t!("Show in the viewport")).changed() {
                if shown {
                    view.hidden.remove(&kind);
                } else {
                    view.hidden.insert(kind);
                }
            }
            ui.label(RichText::new("■").color(Color32::from_rgb(r, g, b)));
            ui.label(RichText::new(format!("{} ({})", kind.label(), list.len())).strong()).on_hover_text(kind.help());
            let b = ui
                .add_enabled(sel.is_some(), egui::Button::new(icons::PLUS).small())
                .on_hover_text(t!("{} Add from selection", kind.label()))
                .on_disabled_hover_text(t!("First select the parent group (or the start node)"));
            if b.clicked() {
                if let Some(n) = sel {
                    let size = area_size(o, n);
                    let r = o.map.add_area(kind, n, size);
                    if let Ok(a) = &r {
                        o.map.selection.set([a.start]);
                    }
                    st.message.report(kind.label(), r, |a| {
                        if a.created {
                            t!("{} created – adjust the size with the gizmo on width/height", o.map.name(a.start))
                        } else {
                            t!("existing nodes starting at “{}” registered", o.map.name(a.start))
                        }
                    });
                }
            }
        });
        if list.is_empty() {
            continue;
        }
        ui.indent(("areas", kind.tag()), |ui| {
            for a in &list {
                ui.horizontal(|ui| {
                    if ui.small_button(icons::X).on_hover_text(t!("Remove entry from the XML (TGs stay in the i3d)")).clicked() {
                        let el = a.el;
                        let r = o.map.edit_placeable(t!("Remove area"), |x, _| x.remove(el));
                        st.message.report(kind.label(), r, |_| t!("Entry removed").into());
                    }
                    let complete = a.start.is_some() && a.a.is_some() && (a.b.is_some() || !kind.three_points());
                    if !complete {
                        ui.label(RichText::new(icons::WARNING).color(theme.warn.c())).on_hover_text(t!("Entry incomplete"));
                    }
                    let refs: Vec<&String> = [&a.start, &a.a, &a.b].into_iter().flatten().collect();
                    let each = (ui.available_width() - 8.0 * refs.len() as f32) / refs.len().max(1) as f32;
                    for r in refs {
                        node_link_w(ui, o, r, requests, each);
                    }
                });
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------- Trigger

fn triggers_section(ui: &mut egui::Ui, view: &mut PlaceableViewState, o: &mut OpenMap, requests: &mut Vec<PanelRequest>) {
    let list = view.triggers(o).to_vec();
    ui.checkbox(&mut view.show_triggers, t!("Show in the viewport"));
    if list.is_empty() {
        ui.label(RichText::new(t!("No triggers found.")).weak());
        return;
    }
    for kind in TriggerKind::ALL {
        let of_kind: Vec<&Trigger> = list.iter().filter(|t| t.kind == kind).collect();
        if of_kind.is_empty() {
            continue;
        }
        let [r, g, b] = kind.color();
        let id = ui.make_persistent_id(("trigger_kind", kind as u8));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| {
                let mut shown = !view.hidden_triggers.contains(&kind);
                if ui.checkbox(&mut shown, "").on_hover_text(t!("Show in the viewport")).changed() {
                    if shown {
                        view.hidden_triggers.remove(&kind);
                    } else {
                        view.hidden_triggers.insert(kind);
                    }
                }
                ui.label(RichText::new("■").color(Color32::from_rgb(r, g, b)));
                ui.add(egui::Label::new(format!("{} ({})", kind.label(), of_kind.len())).truncate());
            })
            .body(|ui| {
                for t in of_kind {
                    ui.horizontal(|ui| {
                        let w = ui.available_width() * 0.5;
                        match &t.reference {
                            Some(r) => node_link_w(ui, o, r, requests, w),
                            None => {
                                let n = t.node;
                                let sel = o.map.selection.contains(n);
                                let resp = ui.scope(|ui| {
                                    ui.set_max_width(w);
                                    ui.add(egui::Label::new(RichText::new(o.map.name(n)).strong().color(if sel { ui.visuals().selection.stroke.color } else { ui.visuals().text_color() })).truncate().sense(Sense::click()))
                                });
                                if resp.inner.clicked() {
                                    o.map.selection.set([n]);
                                }
                                if resp.inner.double_clicked() {
                                    requests.push(PanelRequest::FocusSelection);
                                }
                            }
                        }
                        ui.add(egui::Label::new(RichText::new(&t.label).weak().small()).truncate()).on_hover_text(&t.label);
                    });
                }
            });
    }
}

// ---------------------------------------------------------------------------------------------- Marker

/// Vorschaubild eines Marker-Symbols (oder ein Platzhalter).
fn marker_thumb(ui: &mut egui::Ui, view: &mut PlaceableViewState, map: &MapDocument, filename: &str, size: f32) {
    match view.icons.get(ui.ctx(), map, filename) {
        Some(icon) => {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
            ui.painter().rect_filled(rect, 3.0, Color32::from_gray(25));
            ui.painter().image(icon.texture.id(), rect, icon.uv, Color32::WHITE);
        }
        None => {
            ui.add_sized([size, size], egui::Label::new(icons::QUESTION));
        }
    }
}

/// Auswahlliste der Basegame-Symbole; gibt den gewählten Dateinamen zurück.
fn marker_combo(ui: &mut egui::Ui, view: &mut PlaceableViewState, map: &MapDocument, id: impl std::hash::Hash + std::fmt::Debug, current: Option<&str>) -> Option<String> {
    let mut chosen = None;
    let text = current.map(scene::placeable::markers::icon_name).unwrap_or_else(|| t!("Choose symbol…").into());
    egui::ComboBox::from_id_salt(id).width(130.0).selected_text(text).height(420.0).show_ui(ui, |ui| {
        for name in MARKER_ICONS {
            let file = marker_file(name);
            ui.horizontal(|ui| {
                marker_thumb(ui, view, map, &file, 22.0);
                if ui.selectable_label(current == Some(file.as_str()), *name).clicked() {
                    chosen = Some(file.clone());
                }
            });
        }
    });
    chosen
}

fn markers_section(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, view: &mut PlaceableViewState, o: &mut OpenMap, requests: &mut Vec<PanelRequest>) {
    let list = o.map.placeable().map(|x| scene::placeable::markers::markers(x.doc())).unwrap_or_default();
    ui.checkbox(&mut view.show_marker_icons, t!("Render symbols in the viewport"))
        .on_hover_text(t!("Shows the FS25 markers (e.g. milk, food) above their node, as in the game"));
    let sel = selected_one(&o.map);
    ui.horizontal(|ui| {
        let label = match sel {
            Some(n) => t!("For “{}”:", o.map.name(n)),
            None => t!("Select a node, then a symbol:").into(),
        };
        ui.add(egui::Label::new(RichText::new(label).weak()).truncate());
    });
    ui.add_enabled_ui(sel.is_some(), |ui| {
        if let (Some(file), Some(n)) = (marker_combo(ui, view, &o.map, "marker_new", None), sel) {
            let r = o.map.edit_placeable(t!("Trigger symbol"), |x, map| x.set_marker(map, n, &file));
            st.message.report(t!("Trigger symbol"), r, |_| t!("{} on “{}”", scene::placeable::markers::icon_name(&file), o.map.name(n)));
        }
    });
    if list.is_empty() {
        ui.label(RichText::new(t!("No trigger symbols yet.")).weak());
        return;
    }
    ui.add_space(4.0);
    for mk in &list {
        ui.horizontal(|ui| {
            marker_thumb(ui, view, &o.map, &mk.filename, 22.0);
            if let Some(file) = marker_combo(ui, view, &o.map, ("marker", mk.el), Some(&mk.filename)) {
                let el = mk.el;
                let r = o.map.edit_placeable(t!("Trigger symbol"), |x, _| x.set_marker_file(el, &file));
                st.message.report(t!("Trigger symbol"), r, |_| t!("Symbol {}", scene::placeable::markers::icon_name(&file)));
            }
            if ui.small_button(icons::X).on_hover_text(t!("Remove symbol (the node stays)")).clicked() {
                let el = mk.el;
                let r = o.map.edit_placeable(t!("Remove trigger symbol"), |x, _| x.remove_marker(el));
                st.message.report(t!("Trigger symbol"), r, |_| t!("removed").into());
            }
            node_link(ui, o, &mk.node, requests);
        });
    }
}

// ------------------------------------------------------------------------------------------- Füllstände

/// FillType, mit dem ein Haufen gezeigt wird.
fn heap_look<'a>(st: &'a PlaceableToolkitState, p: &FillPlane) -> Option<&'a FillLook> {
    let looks = st.looks.as_deref()?;
    let chosen = st.heap_type.get(&p.el).and_then(|name| looks.iter().find(|l| l.name == *name));
    chosen.or_else(|| heap::default_look(looks, p.fill_types.as_deref(), &p.node))
}

fn fill_section(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, view: &PlaceableViewState, o: &mut OpenMap, requests: &mut Vec<PanelRequest>) {
    let planes = o.map.placeable().map(|x| fill::fill_planes(x.doc())).unwrap_or_default();
    if planes.is_empty() {
        ui.label(RichText::new(t!("No fill planes (fillPlane, foodPlane, strawPlane, …) in the XML.")).weak());
        return;
    }
    ui.label(RichText::new(t!("Preview only – shows how the planes rise in the game (from minY to maxY). The i3d stays unchanged.")).weak().small());
    if planes.iter().any(|p| p.kind == FillKind::Heap) {
        ui.label(RichText::new(t!("Heaps are an example: in the game their shape depends on where the material is unloaded.")).weak().small());
        if st.looks.is_none() {
            st.looks = Some(heap::fill_looks(&o.map));
        }
    }
    // Platz für Tag und Node-Name, in schmalen Fenstern höchstens die Hälfte
    let name_width = (ui.available_width() * 0.5).min(260.0);
    egui::Grid::new("fill_grid").num_columns(3).striped(true).spacing([10.0, 3.0]).show(ui, |ui| {
        for p in &planes {
            ui.vertical(|ui| {
                ui.set_min_width(name_width);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.tag).strong());
                    node_link(ui, o, &p.node, requests);
                });
                let mut info = p.context.clone();
                if let Some(f) = &p.fill_types {
                    info.push_str(&format!(" · {f}"));
                }
                if p.kind == FillKind::Moving {
                    info.push_str(&format!(" · Y {} … {}", scene::math::fmt_g(p.min_y), scene::math::fmt_g(p.max_y)));
                }
                if let Some(liters) = heap_node(o, p).ok().and_then(|n| view.heaps.content(n)) {
                    info.push_str(&format!(" · {liters:.0} l"));
                }
                ui.label(RichText::new(info).weak().small());
            });
            match p.kind {
                FillKind::Heap if heap_node(o, p).is_err() => {
                    ui.label(RichText::new(t!("No volume mesh")).weak()).on_hover_text(t!("The node needs a closed mesh that encloses the space to be filled."));
                }
                kind => ui.vertical(|ui| {
                    // Ohne Vorschau zeigt der Viewport die i3d: Ebenen liegen dort meist oben, Haufen fehlen
                    let idle = if kind == FillKind::Heap { 0.0 } else { 1.0 };
                    let mut level = st.fill.get(&p.el).copied().unwrap_or(idle) * 100.0;
                    let r = ui.add(egui::Slider::new(&mut level, 0.0..=100.0).suffix(" %").max_decimals(0));
                    if r.changed() {
                        st.fill.insert(p.el, level / 100.0);
                    }
                    if kind == FillKind::Heap {
                        heap_type_combo(ui, st, p);
                    }
                }).inner,
            }
            if st.fill.contains_key(&p.el) {
                if ui.small_button(icons::ARROW_COUNTER_CLOCKWISE).on_hover_text(t!("Reset preview")).clicked() {
                    st.fill.remove(&p.el);
                }
            } else {
                ui.label("");
            }
            ui.end_row();
        }
    });
    if !st.fill.is_empty() && ui.button(t!("{} Reset all", icons::ARROW_COUNTER_CLOCKWISE)).clicked() {
        st.fill.clear();
    }
}

/// Volumen-Node eines Haufens, sofern er ein Mesh hat.
fn heap_node(o: &OpenMap, p: &FillPlane) -> Result<NodeId, ()> {
    let n = o.map.placeable().filter(|_| p.kind == FillKind::Heap).and_then(|x| x.node(&o.map, &p.node));
    n.filter(|&n| o.map.mesh(n).is_some()).ok_or(())
}

/// FillType des Haufens wählen; zeigt ihn gleich voll, wenn noch keine Vorschau läuft.
fn heap_type_combo(ui: &mut egui::Ui, st: &mut PlaceableToolkitState, p: &FillPlane) {
    let Some(current) = heap_look(st, p).map(|l| l.name.clone()) else { return };
    let mut chosen = None;
    egui::ComboBox::from_id_salt(("heap_type", p.el)).width(130.0).truncate().selected_text(&current).height(420.0).show_ui(ui, |ui| {
        for l in st.looks.iter().flatten() {
            if ui.selectable_label(l.name == current, &l.name).clicked() {
                chosen = Some(l.name.clone());
            }
        }
    });
    if let Some(name) = chosen {
        st.heap_type.insert(p.el, name);
        st.fill.entry(p.el).or_insert(1.0);
    }
}

// -------------------------------------------------------------------------------------------- Vorschau

/// Abspielen weiterzählen und die Vorschau-Posen (Animation + Füllstände) setzen.
fn update_preview(ui: &egui::Ui, st: &mut PlaceableToolkitState, view: &mut PlaceableViewState, o: &mut OpenMap, gizmo_active: bool) {
    if gizmo_active {
        // Während der Nutzer einen Node bewegt, gilt der Zustand der i3d.
        st.preview = None;
        st.play = None;
    }
    let own_clip = |x: &PlaceableXml, el| animated::animated_objects(x.doc()).iter().any(|a| a.el == el && a.clips.iter().any(|c| c.filename.is_empty()));
    if st.preview.is_some_and(|el| o.map.placeable().is_some_and(|x| own_clip(x, el))) {
        // Fehler meldet unten der Clip, der sie braucht
        let _ = o.map.open_animation();
    }
    if st.preview.is_none() {
        st.clip_sources.clear();
    }
    view.heaps.wanted.clear();
    let Some(x) = o.map.placeable() else {
        o.map.drive_preview(PreviewOwner::Placeable, false, &[]);
        st.previewing = false;
        return;
    };
    let objs = animated::animated_objects(x.doc());
    let mut poses = Vec::new();
    if let Some(el) = st.preview {
        match objs.iter().find(|a| a.el == el) {
            Some(obj) => {
                let mut t = st.cursor.get(&el).copied().unwrap_or(0.0);
                if let Some(p) = st.play.filter(|p| p.obj == el) {
                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                    let step = dt / obj.duration.max(0.01);
                    t = if p.to > t { (t + step).min(p.to) } else { (t - step).max(p.to) };
                    if (t - p.to).abs() < 1e-6 {
                        st.play = None;
                    }
                    st.cursor.insert(el, t);
                    ui.ctx().request_repaint();
                }
                poses.extend(animated::poses(&o.map, x, obj, t));
                for (i, clip) in obj.clips.iter().enumerate() {
                    let source = (!clip.filename.is_empty()).then(|| {
                        let path = ClipSource::path(&o.map, x, &clip.filename);
                        &*st.clip_sources.entry(path).or_insert_with_key(|p| ClipSource::load(p, o.map.path_config()).map_err(|e| e.to_string()))
                    });
                    let result = match source {
                        Some(Err(e)) => Err(e.clone()),
                        Some(Ok(s)) => animated::clip_poses(&o.map, x, clip, Some(s), t).map_err(|e| e.to_string()),
                        None => animated::clip_poses(&o.map, x, clip, None, t).map_err(|e| e.to_string()),
                    };
                    match result {
                        Ok(p) => {
                            st.clip_errors.remove(&(el, i));
                            poses.extend(p);
                        }
                        Err(e) => {
                            st.clip_errors.insert((el, i), e);
                        }
                    }
                }
            }
            None => {
                st.preview = None;
                st.play = None;
            }
        }
    }
    if !st.fill.is_empty() {
        let planes = fill::fill_planes(x.doc());
        st.fill.retain(|el, _| planes.iter().any(|p| p.el == *el));
        for p in &planes {
            if let Some(&level) = st.fill.get(&p.el) {
                poses.extend(fill::pose(&o.map, x, p, level));
                if let Ok(node) = heap_node(o, p) {
                    view.heaps.wanted.push(HeapRequest { node, params: HeapParams::read(x.doc(), p.el), level, look: heap_look(st, p).cloned() });
                }
            }
        }
    }
    if !o.map.drive_preview(PreviewOwner::Placeable, !st.previewing, &poses) {
        // Das Animationsfenster hat übernommen
        st.stop();
        poses.clear();
    }
    st.previewing = !poses.is_empty();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybinds::Keybinds;

    const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="shed" version="1.6">
  <Files/>
  <Scene>
    <TransformGroup name="shed" nodeId="1">
      <TransformGroup name="door01" nodeId="2"/>
      <TransformGroup name="doorTrigger01" nodeId="3"/>
    </TransformGroup>
  </Scene>
</i3D>
"#;

    const XML: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\n<placeable type=\"simplePlaceable\">\n    <base>\n        <filename>shed.i3d</filename>\n    </base>\n\n    <i3dMappings>\n    </i3dMappings>\n</placeable>\n";

    fn open_map(dir: &Path) -> OpenMap {
        std::fs::write(dir.join("shed.i3d"), I3D).unwrap();
        std::fs::write(dir.join("shed.xml"), XML).unwrap();
        let doc = i3dxml::Document::parse(I3D).unwrap();
        let map = scene::MapDocument::from_document(doc, Some(dir.join("shed.i3d")), scene::PathConfig::with_game_dir("G:/game"));
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        let _ = Keybinds::default();
        OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() }
    }

    struct Harness {
        ctx: egui::Context,
        theme: Theme,
        st: PlaceableToolkitState,
        view: PlaceableViewState,
        o: OpenMap,
        time: f64,
        out: Option<egui::FullOutput>,
    }

    impl Harness {
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(620.0, 2400.0))),
                events,
                time: Some(self.time),
                predicted_dt: 0.1,
                ..Default::default()
            };
            let (st, view, o, theme) = (&mut self.st, &mut self.view, &mut self.o, &self.theme);
            let mut requests = Vec::new();
            self.out = Some(self.ctx.run_ui(raw, |root| ui(root, st, view, Some(o), theme, &mut requests, false)));
        }

        fn find(&self, text: &str) -> Option<Pos2> {
            self.out.as_ref()?.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == text || (text.ends_with('*') && t.galley.text().starts_with(text.trim_end_matches('*'))) => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
        }

        fn click(&mut self, text: &str) {
            let pos = self.find(text).unwrap_or_else(|| panic!("„{text}“ nicht gefunden ({:?})", self.st.message));
            let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(pos), b(true)]);
            self.frame(vec![b(false)]);
            self.frame(Vec::new());
        }

        fn select(&mut self, name: &str) {
            let n = self.o.map.find_by_name(name).unwrap();
            self.o.map.selection.set([n]);
            self.frame(Vec::new());
        }
    }

    /// `<clip>` aus einer eigenen i3d läuft mit, ohne die i3d des Gebäudes zu ändern.
    #[test]
    fn clips_play_in_the_preview() {
        use scene::animation::anim::{Animation, AnimationSet, Clip, Key, Pose, Track};
        let dir = std::env::temp_dir().join(format!("be-ptk-clip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gate = r#"<i3D name="g" version="1.6"><Files/><Scene><TransformGroup name="g" nodeId="9"/></Scene><Animation externalAnimFile="gate.i3d.anim"/></i3D>"#;
        std::fs::write(dir.join("gate.i3d"), gate).unwrap();
        let key = |time, x| Key { time, pose: Pose { translation: Some([x, 0.0, 0.0]), ..Default::default() }, linear: 0 };
        let clip = Clip { name: "auf".into(), duration: 500.0, tracks: vec![Track { node_id: 9, keys: vec![key(0.0, 0.0), key(500.0, 4.0)] }] };
        std::fs::write(dir.join("gate.i3d.anim"), Animation { sets: vec![AnimationSet { name: "s".into(), clips: vec![clip] }], ..Default::default() }.to_bytes()).unwrap();
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut h = Harness { ctx, theme, st: Default::default(), view: Default::default(), o: open_map(&dir), time: 0.0, out: None };
        let objects = "<animatedObjects><animatedObject saveId=\"x\"><animation duration=\"1\"><clip name=\"auf\" rootNode=\"0>0\" filename=\"gate.i3d\"/><clip name=\"auf\" rootNode=\"0>0\"/></animation></animatedObject></animatedObjects>";
        std::fs::write(dir.join("shed.xml"), XML.replace("    <i3dMappings>", &format!("    {objects}\n    <i3dMappings>"))).unwrap();
        h.view.toolkit_open = true;
        h.frame(Vec::new());
        let before = h.o.map.document().write();
        h.click(&format!("{} Open", icons::PLAY));
        for _ in 0..15 {
            h.frame(Vec::new());
        }
        let door = h.o.map.find_by_name("door01").unwrap();
        assert_eq!(h.o.map.world_matrix(door).unwrap().w_axis.x, 4.0);
        let errors: Vec<_> = h.st.clip_errors.iter().map(|(k, e)| (k.1, e.contains("no animation"))).collect();
        assert_eq!(errors, [(1, true)], "der Clip ohne Datei nennt den Grund");

        // Das Animationsfenster übernimmt, das Toolkit gibt nach
        let shed = h.o.map.find_by_name("shed").unwrap();
        assert!(h.o.map.drive_preview(PreviewOwner::Animation, true, &[(shed, Transform::IDENTITY, true)]));
        h.frame(Vec::new());
        assert_eq!(h.o.map.preview_owner(), Some(PreviewOwner::Animation));
        assert!(h.st.preview.is_none());
        assert_eq!(h.o.map.world_matrix(door).unwrap().w_axis.x, 0.0);
        assert_eq!(h.o.map.document().write(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ablauf wie beschrieben: Tor wählen → neues Animated Object → Torseite wählen → Keyframe 1 → drehen →
    /// Keyframe 2 → Trigger → abspielen. Die i3d bleibt dabei im geschlossenen Zustand.
    #[test]
    fn door_workflow_records_keys_and_plays() {
        let dir = std::env::temp_dir().join(format!("be-ptk-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut h = Harness { ctx, theme, st: Default::default(), view: Default::default(), o: open_map(&dir), time: 0.0, out: None };
        h.view.toolkit_open = true;
        h.frame(Vec::new());
        assert!(h.o.map.placeable().is_some(), "XML automatisch gefunden: {:?}", h.st.message);
        assert_eq!(h.o.map.placeable().unwrap().source, XmlSource::Base);

        h.select("shed");
        h.click(&format!("{} New animated object", icons::PLUS_CIRCLE));
        let objs = animated::animated_objects(h.o.map.placeable().unwrap().doc());
        assert_eq!(objs.len(), 1, "{:?}", h.st.message);
        assert_eq!(objs[0].save_id, "shed");

        h.select("door01");
        h.click(&format!("{} Set keyframe at 0 %", icons::DIAMOND));
        assert_eq!(h.st.cursor.get(&objs[0].el), Some(&1.0), "Cursor springt auf 100 %");
        let door = h.o.map.find_by_name("door01").unwrap();
        let open = Transform { rotation_deg: Vec3::new(0.0, 90.0, 0.0), ..Transform::IDENTITY };
        h.o.map.execute(Command::SetTransform { node: door, transform: open }).unwrap();
        h.frame(Vec::new());
        h.click(&format!("{} Set keyframe at 100 %", icons::DIAMOND));
        assert_eq!(h.o.map.local_transform(door).rotation_deg, Vec3::ZERO, "zurück auf 0 %: {:?}", h.st.message);
        let o = &animated::animated_objects(h.o.map.placeable().unwrap().doc())[0];
        assert_eq!(o.parts.len(), 1);
        let times: Vec<f32> = o.parts[0].keys.iter().map(|k| k.time).collect();
        assert_eq!(times, [0.0, 1.0]);
        assert_eq!(o.parts[0].keys[1].rotation, Some(Vec3::new(0.0, 90.0, 0.0)));
        // Keyframe 2 + Zurücksetzen ist ein Undo-Schritt
        assert_eq!(h.o.map.undo_label(), Some("Set keyframe"));

        h.select("doorTrigger01");
        h.click("From selection");
        let o = &animated::animated_objects(h.o.map.placeable().unwrap().doc())[0];
        assert_eq!(o.controls.trigger.as_deref(), Some("doorTrigger01"));

        // Abspielen: Pose nur in der Vorschau, die i3d bleibt geschlossen
        let i3d_before = h.o.map.document().write();
        h.click(&format!("{} Open", icons::PLAY));
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        let world = h.o.map.world_matrix(door).unwrap();
        assert!(world.abs_diff_eq(open.matrix(), 1e-4), "offen im Viewport: {world:?}");
        assert_eq!(h.o.map.document().write(), i3d_before);
        assert!(h.st.play.is_none(), "am Ende angehalten");
        h.click(&format!("{} Close", icons::REWIND));
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        assert!(h.o.map.world_matrix(door).unwrap().abs_diff_eq(Transform::IDENTITY.matrix(), 1e-4));
        h.click(&format!("{} End preview", icons::STOP));
        assert!(!h.o.map.has_preview());

        // Speichern schreibt Keyframes, Trigger und Mappings
        let (saved, _) = h.o.map.save_placeable().unwrap();
        assert!(saved.is_some());
        let text = std::fs::read_to_string(dir.join("shed.xml")).unwrap();
        assert!(text.contains("<keyFrame time=\"1\" rotation=\"0 90 0\"/>"), "{text}");
        assert!(text.contains("triggerNode=\"doorTrigger01\""), "{text}");
        assert!(text.contains("<i3dMapping id=\"door01\" node=\"0>0\"/>"), "{text}");
    }

    /// Clear Area aus einer leeren Gruppe: neue TGs, XML-Eintrag, Auswahl auf dem Start.
    #[test]
    fn area_button_creates_nodes() {
        let dir = std::env::temp_dir().join(format!("be-ptk-area-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut h = Harness { ctx, theme, st: Default::default(), view: Default::default(), o: open_map(&dir), time: 0.0, out: None };
        h.frame(Vec::new());
        h.select("shed");
        // erste „+“-Schaltfläche = Clear Areas
        h.click(icons::PLUS);
        let x = h.o.map.placeable().unwrap();
        assert_eq!(areas::areas(x.doc(), AreaKind::Clear).len(), 1, "{:?}", h.st.message);
        let start = h.o.map.selection.nodes()[0];
        assert_eq!(h.o.map.name(start), "clearAreaStart01");
        assert_eq!(h.o.map.children(start).len(), 2);
    }
}

#[cfg(test)]
mod basegame_garage {
    use super::*;

    /// Basegame-Garage (lange Node-Namen, Clips, fünf Animated Objects) in einem 300 pt schmalen Tab: nichts
    /// ragt über den Rand (Regressionstest: lange Namen verbreiterten die ganze Spalte).
    #[test]
    #[ignore]
    fn sentinel_garage_fits_narrow_panel() {
        let src = Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/placeables/agi/sentinelGarage");
        let dir = std::env::temp_dir().join(format!("be-ptk-width-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["sentinelGarage.i3d", "sentinelGarage.xml"] {
            std::fs::copy(src.join(f), dir.join(f)).unwrap();
        }
        let doc = i3dxml::Document::load(dir.join("sentinelGarage.i3d")).unwrap();
        let map = scene::MapDocument::from_document(doc, Some(dir.join("sentinelGarage.i3d")), scene::PathConfig::with_game_dir("G:/game"));
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        let mut o = OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() };
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut st = PlaceableToolkitState::default();
        let mut view = PlaceableViewState::default();
        for _ in 0..3 {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 6000.0))), ..Default::default() };
            let out = ctx.run_ui(raw, |root| ui(root, &mut st, &mut view, Some(&mut o), &theme, &mut Vec::new(), false));
            assert_eq!(o.map.placeable().map(|x| x.source), Some(XmlSource::SimilarName));
            let over: Vec<String> = out
                .shapes
                .iter()
                .filter(|c| c.shape.visual_bounding_rect().right() > 302.0)
                .map(|c| match &c.shape {
                    egui::Shape::Text(t) => t.galley.text().chars().take(50).collect(),
                    s => format!("{:?}", s.visual_bounding_rect()),
                })
                .collect();
            assert!(over.is_empty(), "über den Rand: {over:?}");
        }
    }

    /// Vorschau-Pose erreicht die Render-Instanzen (großes Tor der Basegame-Garage bei 0 %: die i3d speichert
    /// das Tor offen, rotation 0 = Keyframe bei 100 %).
    #[test]
    #[ignore]
    fn preview_moves_render_instances() {
        let src = Path::new("C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/placeables/agi/sentinelGarage");
        let dir = std::env::temp_dir().join(format!("be-ptk-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["sentinelGarage.i3d", "sentinelGarage.i3d.shapes", "sentinelGarage.xml"] {
            std::fs::copy(src.join(f), dir.join(f)).unwrap();
        }
        let mut map = scene::MapDocument::open_with(dir.join("sentinelGarage.i3d"), scene::OpenOptions { paths: scene::PathConfig::with_game_dir("G:/game"), load_shapes: true }).unwrap();
        map.open_placeable(&dir.join("sentinelGarage.xml"), XmlSource::User).unwrap();
        let (_, table) = crate::render_sync::build_geometry(&map);
        let mut sync = crate::render_sync::RenderSync::extract(&map, &table);
        map.take_changes();
        let x = map.placeable().unwrap();
        let objs = animated::animated_objects(x.doc());
        let gate = objs.iter().find(|o| o.save_id == "sentinelGarageGateBig").unwrap();
        let frame = x.node(&map, "sentinelGarageGateBigFrame").unwrap();
        assert!(animated::poses(&map, x, gate, 1.0).iter().any(|p| p.0 == frame && p.1.rotation_deg == map.local_transform(frame).rotation_deg));
        let poses = animated::poses(&map, x, gate, 0.0);
        let slot_of = |sync: &crate::render_sync::RenderSync, n: NodeId| map.subtree(n).iter().find_map(|m| sync.node_slots.get(m).map(|s| s.0 as usize));
        let slot = slot_of(&sync, frame).expect("Tor hat Meshes");
        let before = sync.instances[slot].model;
        map.set_preview_pose(&poses);
        let changes = map.take_changes();
        assert!(!changes.transforms_changed.is_empty());
        let up = sync.apply_changes(&map, &changes);
        assert!(!up.rebuild);
        let after = sync.instances[slot].model;
        assert!(!after.abs_diff_eq(before, 1e-3), "Instanz bewegt sich mit der Vorschau");
        eprintln!("Tor-Slot {slot}: {:?} -> {:?}, Welt {:?}", before.w_axis, after.w_axis, map.world_matrix(frame).map(|m| m.w_axis));
    }
}

