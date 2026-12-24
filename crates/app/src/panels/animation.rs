//! Fenster „Animation“: Clips der `.i3d.anim` abspielen und bearbeiten. Daten und Undo liegen in `scene::animation`.
//!
//! Die Vorschau überschreibt nur die Anzeige ([`scene::MapDocument::drive_preview`]), die i3d bleibt unverändert. Beim
//! Aufnehmen gilt das auch: Bewegt der Nutzer einen Node, während ein Zeitpunkt gezeigt wird, nimmt [`tick`] die neue
//! Lage als Keyframe auf und macht die Bewegung in der i3d rückgängig.

use std::sync::Arc;

use eframe::egui::{self, vec2, Pos2, Rect, RichText, Sense, Stroke};
use egui_phosphor::regular as icons;
use render::glam::Vec3;
use scene::animation::anim::{mask, wrap_time, Animation, Clip, Pose, Track};
use scene::animation::{key_pose, posed, unique_name, ClipBinding, ClipRef};
use scene::{MapDocument, NodeId, PreviewOwner, SceneError, Transform};

use super::attributes::DragEvents;
use super::widgets::{form_row, group, Message, FOOTER_BUTTON};
use super::{OpenMap, PanelRequest};
use crate::dialog::bar;
use crate::theme::Theme;

/// Gemeinsame Beschriftungsspalte.
const LABEL: f32 = 96.0;
const ROW: f32 = 18.0;
const RULER: f32 = 18.0;

/// Ausgewählter Keyframe.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyRef {
    node_id: u32,
    index: usize,
}

/// Bewegung im Viewport, die ein Keyframe wird.
struct Recording {
    undo_id: u64,
    node_count: usize,
    nodes: Vec<NodeId>,
}

struct Bound {
    animation: Arc<Animation>,
    clip: ClipRef,
    revision: u64,
    binding: ClipBinding,
}

pub struct AnimationState {
    clip: ClipRef,
    /// Zeit-Cursor (ms).
    time: f32,
    playing: bool,
    looping: bool,
    speed: f32,
    /// Bewegungen im Viewport werden Keyframes.
    auto_key: bool,
    /// Die Pose bei `time` wird gezeigt.
    active: bool,
    was_active: bool,
    /// Fenster wurde in diesem Bild gezeichnet.
    shown: bool,
    key: Option<KeyRef>,
    recording: Option<Recording>,
    bound: Option<Bound>,
    /// Name, solange das Feld den Fokus hat.
    name: Option<String>,
    status: Message,
}

impl Default for AnimationState {
    fn default() -> Self {
        Self {
            clip: ClipRef::default(),
            time: 0.0,
            playing: false,
            looping: true,
            speed: 1.0,
            auto_key: true,
            active: false,
            was_active: false,
            shown: false,
            key: None,
            recording: None,
            bound: None,
            name: None,
            status: Message::default(),
        }
    }
}

impl AnimationState {
    /// Vorschau beenden; der Zeit-Cursor bleibt.
    pub fn stop(&mut self) {
        self.playing = false;
        self.active = false;
        self.recording = None;
    }

    fn seek(&mut self, time: f32) {
        self.time = time;
        self.playing = false;
        self.active = true;
    }

    fn bind(&mut self, map: &MapDocument) -> Option<&Bound> {
        let a = map.animation()?;
        let clip = self.clip.get(a)?;
        let revision = map.node_revision();
        let fits = |b: &Bound| Arc::ptr_eq(&b.animation, a) && b.clip == self.clip && b.revision == revision;
        if !self.bound.as_ref().is_some_and(fits) {
            self.bound = Some(Bound { animation: a.clone(), clip: self.clip, revision, binding: map.bind_clip(clip) });
        }
        self.bound.as_ref()
    }
}

/// Einmal je Bild nach dem Zeichnen aller Fenster: abspielen, Vorschau zeigen, Bewegungen aufnehmen. `dragging`: Der
/// Nutzer bewegt gerade Objekte im Viewport, `dt` in Sekunden.
pub fn tick(st: &mut AnimationState, open: Option<&mut OpenMap>, dragging: bool, dt: f32, ctx: &egui::Context) {
    let shown = std::mem::take(&mut st.shown);
    let Some(o) = open else { return st.stop() };
    let map = &mut o.map;
    if !shown {
        // Geschlossen oder hinter einem anderen Tab: Dort würde niemand sehen, dass die Lage nur eine Vorschau ist.
        st.stop();
    }
    let duration = match map.animation().and_then(|a| st.clip.get(a)) {
        Some(c) => c.duration,
        None => {
            st.stop();
            0.0
        }
    };
    if dragging && st.active {
        if !st.auto_key {
            st.stop();
        } else {
            st.playing = false;
            if st.recording.is_none() {
                let nodes = map.top_level(map.selection.nodes());
                st.recording = Some(Recording { undo_id: map.undo_id(), node_count: map.node_count(), nodes });
            }
            return;
        }
    }
    if let Some(r) = st.recording.take() {
        match record(map, st.clip, st.time, &r) {
            Ok(0) => {}
            Ok(n) => st.status.ok(format!("{n} Keyframe(s) bei {} s aufgenommen", seconds(st.time))),
            Err(e) => st.status.fail(format!("Keyframe: {e}")),
        }
    }
    if st.playing {
        let next = st.time + dt * 1000.0 * st.speed;
        if st.looping {
            st.time = wrap_time(next, duration);
        } else {
            st.time = next.min(duration);
            st.playing = next < duration;
        }
        ctx.request_repaint();
    }
    let time = st.time;
    let clip = st.clip;
    let poses = match st.active.then(|| st.bind(map)).flatten() {
        Some(b) => map.clip_pose(clip.get(&b.animation).expect("gebunden"), &b.binding, time),
        None => Vec::new(),
    };
    if !map.drive_preview(PreviewOwner::Animation, st.active && !st.was_active, &poses) {
        st.stop();
    }
    st.was_active = st.active;
    map.preview_keying = st.active && st.auto_key;
}

/// Macht die Bewegung aus dem Viewport in der i3d rückgängig und nimmt sie als Keyframes auf (ein Undo-Schritt).
/// `Ok(0)`, wenn nichts bewegt wurde.
fn record(map: &mut MapDocument, clip: ClipRef, time: f32, r: &Recording) -> Result<usize, SceneError> {
    // Abgebrochen, oder es ist mehr passiert als eine Bewegung (z. B. dabei dupliziert)
    if map.undo_id() == r.undo_id || map.node_count() != r.node_count || r.nodes.is_empty() {
        return Ok(0);
    }
    let moved: Vec<(NodeId, Transform)> = r.nodes.iter().map(|&n| (n, map.local_transform(n))).collect();
    map.undo();
    if map.undo_id() != r.undo_id {
        map.redo();
        return Ok(0);
    }
    let result = map.with_transaction("Keyframe aufnehmen", |map| {
        for &(n, t) in &moved {
            let rest = map.local_transform(n);
            let track = track_of(map, clip, n);
            let pose = channels(track, &t, &rest);
            if track.is_none() && time > 0.0 {
                // Sonst stünde der Node im ganzen Clip in der neuen Lage
                let start = Pose { scale: pose.scale.and(key_pose(&rest).scale), ..channels(None, &rest, &rest) };
                map.set_animation_key(clip, n, 0.0, start)?;
            }
            map.set_animation_key(clip, n, time, pose)?;
        }
        Ok(moved.len())
    });
    if result.is_err() {
        map.redo(); // die Bewegung selbst nicht verlieren
    }
    result
}

fn track_of(map: &MapDocument, clip: ClipRef, n: NodeId) -> Option<&Track> {
    clip.get(map.animation()?)?.track(map.node_id_attr(n)?)
}

/// Kanäle, die ein aufgenommener Key bekommt: die der Spur und alle, die von der Ruhelage abweichen. Eine neue Spur
/// beginnt mit Position und Drehung.
fn channels(track: Option<&Track>, t: &Transform, rest: &Transform) -> Pose {
    let has = track.and_then(|t| t.keys.first()).map_or(mask::TRANSLATION | mask::ROTATION, |k| k.pose.mask());
    let differs = |a: Vec3, b: Vec3, eps: f32| (a - b).abs().max_element() > eps;
    let all = key_pose(t);
    Pose {
        translation: all.translation.filter(|_| has & mask::TRANSLATION != 0 || differs(t.translation, rest.translation, 1e-4)),
        rotation: all.rotation.filter(|_| has & mask::ROTATION != 0 || differs(t.rotation_deg, rest.rotation_deg, 1e-3)),
        scale: all.scale.filter(|_| has & mask::SCALE != 0 || differs(t.scale, rest.scale, 1e-5)),
    }
}

fn seconds(ms: f32) -> String {
    format!("{:.2}", ms / 1000.0).replace('.', ",")
}

pub fn ui(ui: &mut egui::Ui, st: &mut AnimationState, open: Option<&mut OpenMap>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    st.shown = true;
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    let map = &mut o.map;
    let load_error = map.open_animation().err().map(|e| e.to_string());
    // Undo oder Löschen kann Clip und Key entfernt haben
    let sets = map.animation().map(|a| a.sets.iter().map(|s| (s.name.clone(), s.clips.iter().map(|c| c.name.clone()).collect::<Vec<_>>())).collect::<Vec<_>>()).unwrap_or_default();
    if map.animation().and_then(|a| st.clip.get(a)).is_none() {
        let set = st.clip.set.min(sets.len().saturating_sub(1));
        st.clip = ClipRef { set, clip: 0 };
        st.key = None;
    }
    if map.animation().and_then(|a| st.clip.get(a)?.track(st.key?.node_id)?.keys.get(st.key?.index)).is_none() {
        st.key = None;
    }
    egui::Panel::bottom("animation_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, map, load_error.as_deref(), theme));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_enabled_ui(load_error.is_none(), |ui| {
                group(ui, theme, "Clip", |ui| clip_group(ui, st, map, &sets));
                let Some(clip) = map.animation().and_then(|a| Some(a.clone()).filter(|a| st.clip.get(a).is_some())) else { return };
                let animation = clip;
                let clip = st.clip.get(&animation).expect("geprüft");
                group(ui, theme, "Abspielen", |ui| playback_group(ui, st, clip));
                group(ui, theme, "Zeitleiste", |ui| timeline_group(ui, st, map, clip, theme, requests));
                group(ui, theme, "Keyframe", |ui| key_group(ui, st, map, clip));
            });
        });
    });
}

fn footer(ui: &mut egui::Ui, st: &mut AnimationState, map: &MapDocument, load_error: Option<&str>, theme: &Theme) {
    let missing = st.bind(map).map_or(0, |b| b.binding.missing.len());
    if let Some(e) = load_error {
        ui.add(egui::Label::new(RichText::new(format!("{} {e}", icons::X_CIRCLE)).color(theme.error.c())).truncate()).on_hover_text(e);
    } else if missing > 0 {
        ui.add(egui::Label::new(RichText::new(format!("{} {missing} animierte Node(s) fehlen in der Szene", icons::WARNING)).color(theme.warn.c())).truncate())
            .on_hover_text("Ihre Keyframes bleiben erhalten. Der GIANTS Editor überspringt beim Laden vermutlich das ganze Set.");
    }
    let hint = match (st.active, st.auto_key) {
        (true, true) => "Vorschau läuft: Bewegungen im Viewport werden Keyframes, die i3d bleibt unverändert.",
        (true, false) => "Vorschau läuft, die i3d bleibt unverändert.",
        _ => "Zeitpunkt wählen oder abspielen, um die Bewegung im Viewport zu sehen.",
    };
    st.status.show_in_footer(ui, theme, hint);
    ui.horizontal(|ui| {
        ui.checkbox(&mut st.auto_key, "Automatisch aufnehmen").on_hover_text(
            "Wer ein Objekt bewegt, während ein Zeitpunkt gezeigt wird, setzt dort einen Keyframe. Ausgeschaltet beendet das Bewegen die Vorschau und ändert wie gewohnt die i3d.",
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = egui::Button::new("Vorschau beenden").min_size(vec2(FOOTER_BUTTON, 0.0));
            if ui.add_enabled(st.active, button).on_hover_text("Objekte wieder so zeigen, wie sie in der i3d stehen").clicked() {
                st.stop();
            }
        });
    });
}

/// Auswahlfeld über die ganze Eingabespalte, liefert die neue Position.
fn combo(ui: &mut egui::Ui, label: &str, names: impl Iterator<Item = String>, current: usize) -> Option<usize> {
    let names: Vec<String> = names.collect();
    let mut picked = None;
    form_row(ui, LABEL, label, "", |ui| {
        ui.add_enabled_ui(!names.is_empty(), |ui| {
            let text = names.get(current).cloned().unwrap_or_else(|| "keiner".into());
            egui::ComboBox::from_id_salt(("animation", label)).width(ui.available_width()).truncate().selected_text(text).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    if ui.selectable_label(i == current, n).clicked() && i != current {
                        picked = Some(i);
                    }
                }
            });
        });
    });
    picked
}

fn full(ui: &egui::Ui) -> [f32; 2] {
    [ui.available_width(), ui.spacing().interact_size.y]
}

fn clip_group(ui: &mut egui::Ui, st: &mut AnimationState, map: &mut MapDocument, sets: &[(String, Vec<String>)]) {
    let mut choose = None;
    if let Some(set) = combo(ui, "Set", sets.iter().map(|s| s.0.clone()), st.clip.set) {
        choose = Some(ClipRef { set, clip: 0 });
    }
    let clips = sets.get(st.clip.set).map(|s| s.1.as_slice()).unwrap_or_default();
    if let Some(clip) = combo(ui, "Clip", clips.iter().cloned(), st.clip.clip) {
        choose = Some(ClipRef { clip, ..st.clip });
    }
    let current = clips.get(st.clip.clip);
    form_row(ui, LABEL, "Name", "So sprechen Gebäude- und Fahrzeug-XML den Clip an", |ui| {
        let mut text = st.name.clone().or_else(|| current.cloned()).unwrap_or_default();
        let r = ui.add_enabled_ui(current.is_some(), |ui| ui.add_sized(full(ui), egui::TextEdit::singleline(&mut text))).inner;
        if r.has_focus() {
            st.name = Some(text.clone());
        }
        if r.lost_focus() {
            st.name = None;
            let text = text.trim().to_string();
            if !text.is_empty() && Some(&text) != current {
                let used = clips.contains(&text);
                let result = if used { Err(SceneError::Invalid(format!("„{text}“ gibt es schon"))) } else { map.edit_clip(st.clip, "Clip umbenennen", |c| Ok(c.name = text.clone())) };
                st.status.report("Clip", result, |_| format!("heißt jetzt „{text}“"));
            }
        }
    });
    form_row(ui, LABEL, "Dauer (s)", "Abgespielt wird von 0 bis hierher. Keyframes dahinter bleiben erhalten.", |ui| {
        let at = st.clip;
        let mut d = map.animation().and_then(|a| at.get(a)).map_or(0.0, |c| c.duration / 1000.0);
        let r = ui.add_enabled_ui(current.is_some(), |ui| ui.add_sized(full(ui), egui::DragValue::new(&mut d).speed(0.01).range(0.001..=3600.0).max_decimals(3))).inner;
        let mut result = Ok(());
        DragEvents::of(&r).apply(map, "Clip-Dauer", |map| result = map.edit_clip(at, "Clip-Dauer", |c| Ok(c.duration = d * 1000.0)));
        if let Err(e) = result {
            st.status.fail(e.to_string());
        }
    });
    ui.horizontal(|ui| {
        if ui.button(format!("{} Neuer Clip", icons::PLUS)).on_hover_text("Leerer Clip von 1 s im gewählten Set. Danach einen Zeitpunkt wählen und Objekte bewegen.").clicked() {
            let set = sets.get(st.clip.set).map_or("characterSet", |s| s.0.as_str());
            let name = unique_name("clip", |n| clips.iter().any(|c| c == n));
            let r = map.add_clip(set, &name, 1000.0);
            if let Ok(at) = &r {
                choose = Some(*at);
            }
            st.status.report("Clip", r, |_| format!("„{name}“ angelegt"));
        }
        if ui.add_enabled(current.is_some(), egui::Button::new(format!("{} Clip löschen", icons::TRASH))).clicked() {
            let name = current.cloned().unwrap_or_default();
            st.stop();
            let r = map.remove_clip(st.clip);
            st.status.report("Clip", r, |_| format!("„{name}“ gelöscht"));
        }
    });
    if let Some(c) = choose {
        st.clip = c;
        st.key = None;
        st.time = 0.0;
        st.playing = false;
    }
}

fn playback_group(ui: &mut egui::Ui, st: &mut AnimationState, clip: &Clip) {
    let end = clip.duration;
    ui.horizontal_wrapped(|ui| {
        if ui.button(icons::SKIP_BACK).on_hover_text("Zum Anfang").clicked() {
            st.seek(0.0);
        }
        let (icon, text) = if st.playing { (icons::PAUSE, "Pause") } else { (icons::PLAY, "Abspielen") };
        if ui.add(egui::Button::new(format!("{icon} {text}")).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
            let play = !st.playing;
            let from = if play && st.time >= end { 0.0 } else { st.time };
            st.seek(from);
            st.playing = play;
        }
        if ui.button(icons::SKIP_FORWARD).on_hover_text("Zum Ende").clicked() {
            st.seek(end);
        }
        ui.checkbox(&mut st.looping, "Schleife").on_hover_text("Nur für die Vorschau. Ob ein Clip im Spiel wiederholt wird, entscheidet das Spiel.");
    });
    form_row(ui, LABEL, "Zeit (s)", "", |ui| {
        let mut t = st.time / 1000.0;
        if ui.add_sized(full(ui), egui::DragValue::new(&mut t).speed(0.005).range(0.0..=end / 1000.0).max_decimals(3)).changed() {
            st.seek(t * 1000.0);
        }
    });
    form_row(ui, LABEL, "Tempo", "Nur für die Vorschau", |ui| {
        ui.add_sized(full(ui), egui::DragValue::new(&mut st.speed).speed(0.01).range(0.05..=10.0).prefix("× ").max_decimals(2));
    });
}

// ------------------------------------------------------------------------------------------------ Zeitleiste

/// Umrechnung zwischen Zeit und Position; `0..duration` füllt die Breite.
#[derive(Clone, Copy)]
struct Scale {
    left: f32,
    width: f32,
    duration: f32,
}

impl Scale {
    fn x(self, t: f32) -> f32 {
        self.left + t / self.duration.max(1e-3) * self.width
    }

    fn time(self, x: f32) -> f32 {
        ((x - self.left) / self.width).clamp(0.0, 1.0) * self.duration
    }

    /// Key, der höchstens `reach` Punkte neben `x` liegt.
    fn key_near(self, t: &Track, x: f32, reach: f32) -> Option<usize> {
        let near = t.keys.iter().enumerate().filter(|(_, k)| (0.0..=self.duration).contains(&k.time)).map(|(i, k)| (i, (self.x(k.time) - x).abs()));
        near.filter(|&(_, d)| d <= reach).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }
}

/// Schritt der Beschriftung: 1, 2 oder 5 mal Zehnerpotenz, mindestens `min` ms.
fn nice_step(min: f32) -> f32 {
    let base = 10f32.powf(min.max(1e-3).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|f| f * base).find(|&s| s >= min).unwrap_or(10.0 * base)
}

fn timeline_group(ui: &mut egui::Ui, st: &mut AnimationState, map: &mut MapDocument, clip: &Clip, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let width = ui.available_width();
    let names = (width * 0.32).clamp(70.0, 220.0);
    // Rand rechts für die Bildlaufleiste
    let scale = |left: f32| Scale { left: left + names + 14.0, width: (width - names - 34.0).max(40.0), duration: clip.duration };

    let (rect, resp) = ui.allocate_exact_size(vec2(width, RULER), Sense::click_and_drag());
    let s = scale(rect.left());
    let p = ui.painter_at(rect);
    let step = nice_step(60.0 / s.width * s.duration.max(1.0));
    let ticks = (s.duration / step).floor() as usize;
    for i in 0..=ticks {
        let t = i as f32 * step;
        let text = format!("{:.*}", if step < 10.0 { 3 } else if step < 100.0 { 2 } else { 1 }, t / 1000.0).replace('.', ",");
        p.text(Pos2::new(s.x(t), rect.top()), egui::Align2::CENTER_TOP, text, egui::FontId::proportional(10.0), theme.text_weak.c());
        p.line_segment([Pos2::new(s.x(t), rect.bottom() - 4.0), Pos2::new(s.x(t), rect.bottom())], Stroke::new(1.0, theme.border.c()));
    }
    if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        st.seek(s.time(pos.x));
    }
    p.line_segment([Pos2::new(s.x(st.time), rect.top()), Pos2::new(s.x(st.time), rect.bottom())], Stroke::new(2.0, theme.accent.c()));
    resp.on_hover_text("Klicken oder ziehen: Zeitpunkt zeigen (Sekunden)");

    if clip.tracks.is_empty() {
        ui.label(RichText::new("Noch keine Keyframes. Zeitpunkt wählen und ein Objekt bewegen oder „Keyframe aufnehmen“ drücken.").weak());
        return;
    }
    let nodes: Vec<Option<NodeId>> = match st.bind(map) {
        Some(b) => clip.tracks.iter().map(|t| b.binding.node(t.node_id)).collect(),
        None => vec![None; clip.tracks.len()],
    };
    let rows = clip.tracks.len();
    egui::ScrollArea::vertical().id_salt("animation_rows").max_height(ROW * 12.0).auto_shrink([false, true]).show_rows(ui, ROW - ui.spacing().item_spacing.y, rows, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for i in range {
            let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
            track_row(ui, st, map, &clip.tracks[i], nodes[i], rect, scale(rect.left()), names, theme, requests);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn track_row(ui: &mut egui::Ui, st: &mut AnimationState, map: &mut MapDocument, track: &Track, node: Option<NodeId>, rect: Rect, s: Scale, names: f32, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let id = ui.id().with(("track", track.node_id));
    let selected = node.is_some_and(|n| map.selection.contains(n));
    if selected {
        ui.painter().rect_filled(rect, 0.0, theme.selection_fill(theme.bg_panel));
    }
    // Name
    let left = Rect::from_min_size(rect.min, vec2(names, ROW));
    let (text, color) = match node {
        Some(n) => (map.name(n), theme.text.c()),
        None => (format!("{} nodeId {}", icons::WARNING, track.node_id), theme.warn.c()),
    };
    let label = ui.put(left, |ui: &mut egui::Ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(&text).color(color)).truncate().sense(Sense::click()))).inner
    });
    let label = label.on_hover_text(match node {
        Some(_) => format!("{text}\nKlick: auswählen, Doppelklick: hinfliegen"),
        None => "Dieser Node fehlt in der Szene. Seine Keyframes bleiben erhalten.".into(),
    });
    if let Some(n) = node.filter(|_| label.clicked()) {
        map.selection.set([n]);
        if label.double_clicked() {
            requests.push(PanelRequest::FocusSelection);
        }
    }

    // Keys
    let area = Rect::from_min_max(Pos2::new(left.right(), rect.top()), rect.right_bottom());
    let resp = ui.interact(area, id, Sense::click_and_drag());
    if resp.drag_started() || resp.clicked() {
        // Beim Ziehen zählt, wo der Knopf gedrückt wurde
        let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
        let hit = origin.and_then(|p| s.key_near(track, p.x, 6.0));
        st.key = hit.map(|index| KeyRef { node_id: track.node_id, index });
        if let Some(n) = node.filter(|_| hit.is_some()) {
            map.selection.set([n]);
        }
        match (hit, resp.interact_pointer_pos()) {
            (Some(i), _) => st.seek(track.keys[i].time),
            (None, Some(p)) => st.seek(s.time(p.x)),
            _ => {}
        }
        if hit.is_some() && resp.drag_started() {
            map.begin_transaction("Keyframe verschieben");
        }
    }
    if let (true, Some(p)) = (resp.dragged(), resp.interact_pointer_pos()) {
        let time = s.time(p.x).round();
        match st.key.filter(|k| k.node_id == track.node_id && map.in_transaction()) {
            Some(k) => {
                // Eine belegte Stelle überspringen: Der Key bleibt, bis der Zeiger weiter ist
                let moved = map.edit_clip(st.clip, "Keyframe verschieben", |c| Ok(c.track_mut(k.node_id).ok_or(SceneError::Invalid("Spur fehlt".into()))?.move_key(k.index, time)?));
                if let Ok(index) = moved {
                    st.key = Some(KeyRef { index, ..k });
                    st.seek(time);
                }
            }
            None => st.seek(s.time(p.x)),
        }
    }
    if resp.drag_stopped() {
        map.commit_transaction();
    }

    // Nach einer Änderung in diesem Bild ist `track` veraltet, das nächste Bild zeigt den neuen Stand.
    let p = ui.painter_at(rect);
    let y = rect.center().y;
    let color = if node.is_none() { theme.warn.c() } else { theme.text.c() };
    p.line_segment([Pos2::new(s.x(0.0), y), Pos2::new(s.x(s.duration), y)], Stroke::new(1.0, theme.border.c()));
    let mut last = f32::NEG_INFINITY;
    let (mut before, mut after) = (0, 0);
    for (i, k) in track.keys.iter().enumerate() {
        if k.time < 0.0 {
            before += 1;
            continue;
        }
        if k.time > s.duration {
            after += 1;
            continue;
        }
        let x = s.x(k.time);
        let chosen = st.key == Some(KeyRef { node_id: track.node_id, index: i });
        // Dichte Keys (bis zu 990 je Spur) nur so oft zeichnen, wie man sie unterscheiden kann
        if x - last < 2.0 && !chosen {
            continue;
        }
        last = x;
        let r = if chosen { 5.5 } else { 4.0 };
        let c = Pos2::new(x, y);
        let points = vec![c + vec2(0.0, -r), c + vec2(r, 0.0), c + vec2(0.0, r), c + vec2(-r, 0.0)];
        p.add(egui::Shape::convex_polygon(points, if chosen { theme.accent.c() } else { color }, Stroke::NONE));
    }
    for (n, x, icon) in [(before, s.x(0.0) - 9.0, icons::CARET_LEFT), (after, s.x(s.duration) + 9.0, icons::CARET_RIGHT)] {
        if n > 0 {
            p.text(Pos2::new(x, y), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(11.0), theme.warn.c());
        }
    }
    p.line_segment([Pos2::new(s.x(st.time), rect.top()), Pos2::new(s.x(st.time), rect.bottom())], Stroke::new(1.0, theme.accent.c()));
    let outside = if before + after > 0 { format!("\n{before} Keyframe(s) vor 0 und {after} nach dem Ende: Sie bleiben erhalten und bestimmen die Bewegung am Rand mit.") } else { String::new() };
    resp.on_hover_text(format!("{} Keyframe(s). Klick: Keyframe auswählen, ziehen: verschieben{outside}", track.keys.len()));
}

// -------------------------------------------------------------------------------------------------- Keyframe

fn key_group(ui: &mut egui::Ui, st: &mut AnimationState, map: &mut MapDocument, clip: &Clip) {
    let nodes = map.top_level(map.selection.nodes());
    let key = st.key.and_then(|k| Some((k, *clip.track(k.node_id)?.keys.get(k.index)?)));
    ui.horizontal_wrapped(|ui| {
        let r = ui
            .add_enabled(!nodes.is_empty(), egui::Button::new(format!("{} Keyframe aufnehmen", icons::DIAMOND)))
            .on_hover_text("Hält die gezeigte Lage der ausgewählten Objekte beim Zeit-Cursor fest")
            .on_disabled_hover_text("Erst ein Objekt auswählen");
        if r.clicked() {
            let (at, time) = (st.clip, st.time);
            let r = map.with_transaction("Keyframe aufnehmen", |map| {
                for &n in &nodes {
                    let shown = if st.active { map.shown_transform(n) } else { map.local_transform(n) };
                    let pose = channels(track_of(map, at, n), &shown, &map.local_transform(n));
                    map.set_animation_key(at, n, time, pose)?;
                }
                Ok::<_, SceneError>(nodes.len())
            });
            st.status.report("Keyframe", r, |n| format!("{n} Objekt(e) bei {} s aufgenommen", seconds(time)));
            st.active = true;
        }
        if ui.add_enabled(key.is_some(), egui::Button::new(format!("{} Keyframe löschen", icons::TRASH))).on_disabled_hover_text("Erst einen Keyframe in der Zeitleiste anklicken").clicked() {
            if let Some((k, _)) = key {
                let r = map.edit_clip(st.clip, "Keyframe löschen", |c| Ok(c.remove_key(k.node_id, k.index).map(|_| ())?));
                st.status.report("Keyframe", r, |_| "gelöscht".into());
                st.key = None;
            }
        }
    });
    let mut time = key.map_or(0.0, |(_, k)| k.time / 1000.0);
    let r = form_row(ui, LABEL, "Zeit (s)", "", |ui| {
        ui.add_enabled_ui(key.is_some(), |ui| ui.add_sized(full(ui), egui::DragValue::new(&mut time).speed(0.005).max_decimals(3))).inner
    });
    let mut failed = None;
    if let Some((k, _)) = key {
        DragEvents::of(&r).apply(map, "Keyframe verschieben", |map| {
            let r = map.edit_clip(st.clip, "Keyframe verschieben", |c| Ok(c.track_mut(k.node_id).ok_or(SceneError::Invalid("Spur fehlt".into()))?.move_key(k.index, time * 1000.0)?));
            match r {
                Ok(index) => {
                    st.key = Some(KeyRef { index, ..k });
                    if (0.0..=clip.duration).contains(&(time * 1000.0)) {
                        st.seek(time * 1000.0);
                    }
                }
                Err(e) => failed = Some(e),
            }
        });
    }
    let pose = key.map(|(_, k)| k.pose).unwrap_or_default();
    let shown = posed(Transform::IDENTITY, &pose);
    for (label, bit, value, speed) in [
        ("Position (m)", mask::TRANSLATION, shown.translation, 0.01),
        ("Drehung (°)", mask::ROTATION, shown.rotation_deg, 0.25),
        ("Skalierung", mask::SCALE, shown.scale, 0.01),
    ] {
        let on = pose.mask() & bit != 0;
        form_row(ui, LABEL, label, "", |ui| {
            ui.add_enabled_ui(on, |ui| {
                let gap = ui.spacing().item_spacing.x;
                let each = ((ui.available_width() - 2.0 * gap) / 3.0).max(30.0);
                for (axis, name) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                    let mut v = value[axis];
                    let r = ui.add_sized([each, ui.spacing().interact_size.y], egui::DragValue::new(&mut v).speed(speed).prefix(name).max_decimals(3));
                    let Some((k, _)) = key else { continue };
                    DragEvents::of(&r).apply(map, "Keyframe ändern", |map| {
                        let mut new = value;
                        new[axis] = v;
                        let r = map.edit_clip(st.clip, "Keyframe ändern", |c| {
                            let key = c.track_mut(k.node_id).and_then(|t| t.keys.get_mut(k.index)).ok_or_else(|| SceneError::Invalid("Keyframe fehlt".into()))?;
                            // Nur diese Achse, die anderen behalten ihre genauen Werte
                            let store = |old: &mut Option<[f32; 3]>, v: f32| old.iter_mut().for_each(|o| o[axis] = v);
                            match bit {
                                mask::TRANSLATION => store(&mut key.pose.translation, v),
                                mask::ROTATION => store(&mut key.pose.rotation, v.to_radians()),
                                _ => store(&mut key.pose.scale, v),
                            }
                            Ok(key.time)
                        });
                        match r {
                            Ok(t) if (0.0..=clip.duration).contains(&t) => st.seek(t),
                            Ok(_) => {}
                            Err(e) => failed = Some(e),
                        }
                    });
                }
            });
        });
    }
    if let Some(e) = failed {
        st.status.fail(format!("Keyframe: {e}"));
    }
}

#[cfg(test)]
mod tests;
