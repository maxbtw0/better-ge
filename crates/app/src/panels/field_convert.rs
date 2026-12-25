//! Abschnitt „Alte Felder umwandeln“ im Field Toolkit: FS19/FS22-Felder zu Polygonen, mit Vorschau der neuen Umrisse
//! im Viewport. Logik in `scene::fields::convert`.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui::{self, Color32, Pos2, RichText, Stroke};
use egui_phosphor::regular as icons;
use render::glam::{Vec2, Vec3};
use scene::fields::convert::{outlines, ConvertOptions, LegacyField};
use scene::fields::geom;
use scene::NodeId;

use super::widgets::{self, Message};
use super::OpenMap;
use crate::field_overlay::drape;
use crate::gizmo::View;

const LABEL_W: f32 = 120.0;

/// Wovon die Vorschau abhängt: Revision, Auswahl, alle Felder, Einstellungen.
type Key = (u64, Vec<NodeId>, ConvertOptions);

#[derive(Default)]
pub struct ConvertState {
    options: ConvertOptions,
    only_selection: bool,
    /// Alte Felder der ganzen Karte zur Revision.
    all: Option<(u64, usize)>,
    found: Option<(u64, Vec<NodeId>, Arc<Vec<LegacyField>>)>,
    preview: Option<(Key, Vec<Vec<Vec2>>)>,
    job: Option<(Key, Receiver<Vec<Vec<Vec2>>>)>,
    /// Durchlauf, in dem der Abschnitt zuletzt sichtbar war.
    shown: u64,
}

impl ConvertState {
    fn refresh(&mut self, ctx: &egui::Context, o: &OpenMap) {
        let revision = o.map.revision();
        if self.all.is_none_or(|(r, _)| r != revision) {
            self.all = Some((revision, o.map.legacy_fields(&[]).len()));
        }
        let within = if self.only_selection { o.map.selection.nodes().to_vec() } else { Vec::new() };
        if self.found.as_ref().is_none_or(|(r, w, _)| *r != revision || *w != within) {
            // „Nur Auswahl“ ohne Auswahl heißt keine, nicht alle
            let fields = if self.only_selection && within.is_empty() { Vec::new() } else { o.map.legacy_fields(&within) };
            self.found = Some((revision, within.clone(), Arc::new(fields)));
        }
        if let Some((key, rx)) = &self.job {
            match rx.try_recv() {
                Ok(shapes) => {
                    self.preview = Some((key.clone(), shapes));
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.job = None,
            }
        }
        // „Alte löschen“ ändert die Umrisse nicht
        let key: Key = (revision, within, ConvertOptions { delete_old: false, ..self.options });
        if self.job.is_none() && self.preview.as_ref().is_none_or(|(k, _)| *k != key) {
            let (tx, rx) = channel();
            let (fields, options, ctx) = (self.fields(), self.options, ctx.clone());
            crate::workers().spawn(move || {
                let _ = tx.send(fields.iter().flat_map(|f| outlines(&f.parts, &options)).collect());
                ctx.request_repaint();
            });
            self.job = Some((key, rx));
        }
    }

    fn fields(&self) -> Arc<Vec<LegacyField>> {
        self.found.as_ref().map(|f| f.2.clone()).unwrap_or_default()
    }

    /// Alte Teilflächen dünn, neue Umrisse kräftig mit ihren Punkten.
    pub fn paint(&self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        if painter.ctx().cumulative_pass_nr() > self.shown + 1 {
            return;
        }
        let terrain = o.terrain.as_deref();
        let project = |p: Vec3| view.project(p).map(|q| Pos2::new(q.x, q.y));
        let ring = |points: &[Vec2], stroke: Stroke| {
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                let mut line = Vec::new();
                drape(terrain, Vec3::new(a.x, 0.0, a.y), Vec3::new(b.x, 0.0, b.y), 4.0, 0.2, &mut line);
                line.push(Vec3::new(b.x, terrain.and_then(|t| t.height_at_world(b.x, b.y)).unwrap_or(0.0) + 0.2, b.y));
                for w in line.windows(2) {
                    if let (Some(p), Some(q)) = (project(w[0]), project(w[1])) {
                        painter.line_segment([p, q], stroke);
                    }
                }
            }
        };
        for part in self.fields().iter().flat_map(|f| &f.parts) {
            ring(part, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 170, 60, 150)));
        }
        let green = Color32::from_rgb(90, 230, 120);
        for shape in self.preview.iter().flat_map(|p| &p.1) {
            ring(shape, Stroke::new(2.5, green));
            for p in shape {
                let y = terrain.and_then(|t| t.height_at_world(p.x, p.y)).unwrap_or(0.0) + 0.2;
                if let Some(p) = project(Vec3::new(p.x, y, p.y)) {
                    painter.circle_filled(p, 3.5, green);
                }
            }
        }
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut ConvertState, msg: &mut Message, o: &mut OpenMap) {
    st.shown = ui.ctx().cumulative_pass_nr();
    st.refresh(ui.ctx(), o);
    let total = st.all.map_or(0, |a| a.1);
    if total == 0 {
        ui.label(RichText::new("Keine alten Felder (fieldDimensions) in dieser Karte.").weak());
        return;
    }
    widgets::form_row(ui, LABEL_W, "Umwandeln", "Alte Felder bestehen aus Parallelogrammen unter „fieldDimensions“", |ui| {
        ui.radio_value(&mut st.only_selection, false, format!("alle alten ({total})"));
        ui.radio_value(&mut st.only_selection, true, "Auswahl").on_hover_text("Alte Felder oder eine Gruppe davon auswählen");
    });
    let number = |ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>| {
        ui.add_sized([ui.available_width().min(160.0), ui.spacing().interact_size.y], egui::DragValue::new(v).range(range).speed(0.05).max_decimals(2));
    };
    widgets::form_row(ui, LABEL_W, "Abweichung (m)", "Größer ergibt weniger Punkte, der Rand weicht dafür weiter ab", |ui| number(ui, &mut st.options.tolerance, 0.5..=20.0));
    widgets::form_row(ui, LABEL_W, "Lücken bis (m)", "Schmale Spalten zwischen den alten Teilflächen werden geschlossen", |ui| number(ui, &mut st.options.gap, 0.0..=10.0));
    ui.checkbox(&mut st.options.islands, "Inseln aussparen").on_hover_text("Ein Feld ist ein einziges Polygon. Inseln hängen deshalb über einen 20 cm breiten Schnitt am Rand");
    ui.checkbox(&mut st.options.delete_old, "Alte Felder danach löschen").on_hover_text("Ohne Häkchen bleiben sie unverändert neben den neuen stehen");
    let fields = st.fields();
    let status = match &st.preview {
        _ if fields.is_empty() => "Kein altes Feld ausgewählt".to_string(),
        Some((_, shapes)) => {
            let ha: f32 = shapes.iter().map(|s| geom::area_ha(s)).sum();
            format!("Vorschau: {} neue Felder aus {} alten, {} Punkte, {ha:.2} ha", shapes.len(), fields.len(), shapes.iter().map(Vec::len).sum::<usize>())
        }
        None => "Vorschau wird berechnet …".into(),
    };
    ui.label(RichText::new(status).weak());
    if ui.add_enabled(!fields.is_empty(), egui::Button::new(format!("{} Felder umwandeln", icons::POLYGON))).clicked() {
        let terrain = o.terrain.clone();
        let height = move |x: f32, z: f32| terrain.as_deref().and_then(|t| t.height_at_world(x, z));
        let within = if st.only_selection { o.map.selection.nodes().to_vec() } else { Vec::new() };
        let r = o.map.convert_legacy_fields(&within, &st.options, &height);
        msg.report("Felder umwandeln", r, |r| {
            let skipped = if r.skipped.is_empty() { String::new() } else { format!(", ohne Fläche: {}", r.skipped.join(", ")) };
            format!("{} neue Feld(er) aus {} alten{skipped}", r.fields.len(), r.converted)
        });
    }
}
