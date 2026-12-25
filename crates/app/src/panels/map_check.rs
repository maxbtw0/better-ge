//! Fenster „Map-Prüfung“ (Kategorie Map): schwebende Bäume und Decals, Startpunkt, Verkehr, Rigid Bodies und Zahl der
//! Bäume. Gerechnet wird im Hintergrund, die Logik liegt in `scene::map_check`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, vec2, Align, Color32, Layout, RichText};
use egui_phosphor::regular as icons;
use render::glam::Vec2;
use scene::fields::paint::Severity;
use scene::map_check::{CheckKind, CheckReport, Finding};

use super::widgets::{self, group, Message, FOOTER_BUTTON};
use super::{OpenMap, PanelRequest};
use crate::dialog::bar;
use crate::theme::Theme;

/// Höhe einer Ergebniszeile.
const ROW: f32 = 22.0;
/// Abstand der Kamera zu einem gezeigten Befund (Radius in m).
const FOCUS: f32 = 6.0;

struct Job {
    rx: Receiver<Option<CheckReport>>,
    progress: Arc<Mutex<(f32, String)>>,
    cancel: Arc<AtomicBool>,
    revision: u64,
}

#[derive(Default)]
pub struct MapCheckState {
    /// Abgewählte Prüfungen.
    off: HashSet<CheckKind>,
    job: Option<Job>,
    /// Ergebnis und Szenenstand, für den es gilt.
    report: Option<(CheckReport, u64)>,
    /// Gewählte Zeile.
    current: Option<usize>,
    status: Message,
}

impl MapCheckState {
    /// Andere Map geöffnet.
    pub fn reset(&mut self) {
        self.stop();
        *self = Self { off: std::mem::take(&mut self.off), ..Default::default() };
    }

    fn stop(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn start(&mut self, o: &mut OpenMap, ctx: &egui::Context) {
        self.stop();
        let kinds: Vec<CheckKind> = CheckKind::ALL.into_iter().filter(|k| !self.off.contains(k)).collect();
        let check = o.map.prepare_check(&kinds);
        let (tx, rx) = channel();
        let progress = Arc::new(Mutex::new((0.0, String::new())));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c, ctx) = (progress.clone(), cancel.clone(), ctx.clone());
        let thread = std::thread::Builder::new().name("map-check".into()).spawn(move || {
            let report = check.run(&|share, what| {
                *p.lock().unwrap_or_else(|e| e.into_inner()) = (share, what.to_string());
                !c.load(Ordering::Relaxed)
            });
            let _ = tx.send(report);
            ctx.request_repaint();
        });
        match thread {
            Ok(_) => self.job = Some(Job { rx, progress, cancel, revision: o.map.scene_revision() }),
            Err(e) => self.status.fail(format!("Map-Prüfung: {e}")),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        match job.rx.try_recv() {
            Ok(report) => {
                if let Some(r) = report {
                    self.status.ok(format!("Map-Prüfung: {}", summary(&r)));
                    self.report = Some((r, job.revision));
                    self.current = None;
                }
                self.job = None;
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.status.fail("Map-Prüfung abgebrochen (interner Fehler, siehe Log)");
            }
        }
    }
}

fn summary(r: &CheckReport) -> String {
    match (r.count(Severity::Error), r.count(Severity::Warning)) {
        (0, 0) => "nichts gefunden".into(),
        (e, w) => format!("{e} Fehler, {w} Warnung(en)"),
    }
}

/// 13174 → „13.174“
fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

pub fn ui(ui: &mut egui::Ui, st: &mut MapCheckState, open: Option<&mut OpenMap>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    st.poll(ui.ctx());
    egui::Panel::bottom("map_check_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, o, theme));
    egui::Frame::new().inner_margin(8).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        group(ui, theme, "Prüfungen", |ui| {
            ui.columns(2, |cols| {
                for (i, kind) in CheckKind::ALL.into_iter().enumerate() {
                    let mut on = !st.off.contains(&kind);
                    if cols[i % 2].checkbox(&mut on, kind.label()).on_hover_text(hint(kind)).changed() {
                        if on { st.off.remove(&kind) } else { st.off.insert(kind) };
                    }
                }
            });
        });
        if let Some((r, _)) = &st.report {
            trees(ui, r, theme);
        }
        results(ui, st, o, theme, requests);
        status(ui, st, o, theme);
    });
}

fn hint(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::Trees => "Bäume, deren Stamm über dem Gelände und allen Objekten endet. Bäume außerhalb des Geländes sind Kulisse und zählen nicht",
        CheckKind::Decals => "Liegende Decals, unter denen mindestens zur Hälfte über 5 cm Luft ist. Auf das Gelände projizierte Decals liegen immer richtig",
        CheckKind::StartPoint => "Ohne Startpunkt weiß das Spiel bei einem neuen Spielstand nicht, wo der Spieler beginnt",
        CheckKind::TrafficSplines => "Verkehrs-Splines, die stellenweise mehr als 45 cm über oder unter der Straße verlaufen: Dort schweben Autos oder stecken fest",
        CheckKind::ParkedCars => "Plätze unter „parkedCars“ über 4 cm in der Luft oder über 30 cm im Boden",
        CheckKind::RigidBodies => "Eigene Körper unter einem dynamischen Rigid Body. Die Physik erlaubt dort nur Verbindungskinder",
    }
}

fn trees(ui: &mut egui::Ui, r: &CheckReport, theme: &Theme) {
    group(ui, theme, "", |ui| {
        let title = format!("{} Bäume: {}", icons::TREE, thousands(r.tree_count()));
        widgets::section(ui, "map_check_trees", title, false, |ui| {
            let mut kinds: Vec<_> = r.trees.iter().collect();
            kinds.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
            egui::ScrollArea::vertical().id_salt("map_check_tree_list").max_height(160.0).auto_shrink([false, true]).show(ui, |ui| {
                for (name, n) in kinds {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(thousands(*n)).weak()));
                    });
                }
            });
        });
    });
}

fn severity_icon(s: Severity, theme: &Theme) -> (&'static str, Color32) {
    match s {
        Severity::Error => (icons::X_CIRCLE, theme.error.c()),
        Severity::Warning => (icons::WARNING, theme.warn.c()),
        Severity::Info => (icons::INFO, theme.text_weak.c()),
    }
}

fn results(ui: &mut egui::Ui, st: &mut MapCheckState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    // Platz für die Statuszeile darunter
    let height = (ui.available_height() - 28.0).max(120.0);
    ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
        group(ui, theme, "Ergebnis", |ui| {
            let fill = (height - 48.0).max(60.0);
            ui.set_min_height(fill);
            if let Some(job) = &st.job {
                let (share, what) = job.progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
                ui.add(egui::ProgressBar::new(share).text(what));
                return;
            }
            let Some((report, _)) = &st.report else {
                ui.label(RichText::new("Noch nicht geprüft.").weak());
                return;
            };
            if report.findings.is_empty() {
                ui.label(format!("{} Nichts gefunden.", icons::CHECK_CIRCLE));
                return;
            }
            let mut clicked = None;
            egui::ScrollArea::vertical().id_salt("map_check_results").max_height(fill).auto_shrink([false, false]).show_rows(ui, ROW, report.findings.len(), |ui, rows| {
                for i in rows {
                    let f = &report.findings[i];
                    if finding_row(ui, f, st.current == Some(i), theme).clicked() {
                        clicked = Some((i, f.clone()));
                    }
                }
            });
            if let Some((i, f)) = clicked {
                st.current = Some(i);
                show(o, &f, requests, &mut st.status);
            }
        });
    });
}

fn finding_row(ui: &mut egui::Ui, f: &Finding, selected: bool, theme: &Theme) -> egui::Response {
    let (rect, resp) = widgets::list_row(ui, ROW, selected, Color32::TRANSPARENT, theme);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
    let (icon, color) = severity_icon(f.severity, theme);
    row.add(egui::Label::new(RichText::new(icon).color(color)).selectable(false));
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let height = f.offset.map(|h| format!("{h:+.2} m").replace('.', ",")).unwrap_or_default();
        ui.add(egui::Label::new(RichText::new(height).small().weak()).selectable(false));
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(&f.text).truncate().selectable(false)));
    });
    resp.on_hover_text(if f.node.is_some() { format!("{}\nKlick wählt den Node aus und zeigt die Stelle", f.text) } else { f.text.clone() })
}

/// Node auswählen und die Kamera auf die Stelle richten.
fn show(o: &mut OpenMap, f: &Finding, requests: &mut Vec<PanelRequest>, status: &mut Message) {
    let Some(n) = f.node else { return };
    if !o.map.is_node(n) {
        status.fail("Der Node wurde seit der Prüfung gelöscht");
        return;
    }
    o.map.selection.set([n]);
    match f.at {
        Some(at) => requests.push(PanelRequest::FocusPoint { at: at.to_array(), radius: FOCUS }),
        None => requests.push(PanelRequest::FocusSelection),
    }
}

fn status(ui: &mut egui::Ui, st: &MapCheckState, o: &OpenMap, theme: &Theme) {
    let old = st.report.as_ref().is_some_and(|(_, rev)| *rev != o.map.scene_revision());
    if old && st.job.is_none() && st.status.0.as_ref().is_none_or(|m| m.0) {
        ui.label(RichText::new(format!("{} Die Map wurde seit der Prüfung geändert", icons::CLOCK_COUNTER_CLOCKWISE)).small().color(theme.text_weak.c()));
        return;
    }
    match &st.report {
        _ if st.status.0.is_some() => st.status.show(ui, theme),
        _ => {
            ui.label(RichText::new("Geprüft werden Gelände, Objekte der Map und referenzierte i3ds").small().weak());
        }
    }
}

fn footer(ui: &mut egui::Ui, st: &mut MapCheckState, o: &mut OpenMap, theme: &Theme) {
    let size = vec2(FOOTER_BUTTON, 0.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let running = st.job.is_some();
        if ui.add_enabled(!running, theme.primary_button("Prüfen").min_size(size)).clicked() {
            st.start(o, ui.ctx());
        }
        if running {
            if ui.add(egui::Button::new("Abbrechen").min_size(size)).clicked() {
                st.stop();
                st.status.0 = Some((true, "Prüfung abgebrochen".into()));
            }
            return;
        }
        let Some((report, _)) = &st.report else { return };
        // Alle markierten Nodes, die in der Liste stehen
        let chosen: Vec<Finding> = report.findings.iter().filter(|f| f.kind.can_be_grounded() && f.node.is_some_and(|n| o.map.selection.contains(n))).cloned().collect();
        if report.findings.iter().any(|f| f.kind == CheckKind::StartPoint) && o.map.start_point().is_none() {
            let r = ui.add(egui::Button::new("Startpunkt anlegen").min_size(size)).on_hover_text("Legt „careerStartPoint“ dort an, wohin die Kamera blickt. Danach an die gewünschte Stelle schieben");
            if r.clicked() {
                let at = o.last_view_ray.zip(o.terrain.as_deref()).and_then(|(ray, t)| crate::field_overlay::ray_terrain(t, &ray)).unwrap_or_default();
                let r = o.map.create_start_point(Vec2::new(at.x, at.z));
                if let Ok(n) = r {
                    o.map.selection.set([n]);
                }
                st.status.report("Startpunkt", r, |_| "angelegt".into());
            }
        }
        let button = egui::Button::new("Auf den Boden setzen").min_size(size);
        let r = ui.add_enabled(!chosen.is_empty(), button)
            .on_hover_text("Senkt oder hebt die ausgewählten Objekte der Liste um den gemeldeten Abstand (ein Undo-Schritt)")
            .on_disabled_hover_text("Erst einen Baum, ein Decal oder einen Parkplatz aus der Liste auswählen");
        if r.clicked() {
            let result = o.map.place_on_ground(&chosen);
            let done = result.is_ok();
            st.status.report("Auf den Boden setzen", result, |n| format!("{n} Objekt(e) verschoben"));
            if let Some((report, rev)) = st.report.as_mut().filter(|_| done) {
                report.findings.retain(|f| !chosen.contains(f));
                *rev = o.map.scene_revision();
                st.current = None;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_are_grouped() {
        assert_eq!([0, 999, 1000, 13174, 1234567].map(super::thousands), ["0", "999", "1.000", "13.174", "1.234.567"]);
    }
}
