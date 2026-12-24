//! Teil „TestRunner“ des Fensters Mod-Daten: Lauf starten, Fortschritt, Ergebnis nach Modul.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::mod_data::check::Severity;
use scene::MapDocument;

use super::{finding, open_file, Job, Message, FOOTER_BUTTON};
use crate::panels::widgets::group;
use crate::test_runner::{self, Failure, Programs, Report};
use crate::theme::Theme;

struct Running {
    name: String,
    root: PathBuf,
    job: Job<Result<Report, Failure>>,
    line: Arc<Mutex<String>>,
    started: std::time::Instant,
}

#[derive(Default)]
pub struct TestRun {
    pub programs: Programs,
    /// Nachfrage vor dem Start offen.
    pub ask: bool,
    skip_gui: bool,
    running: Option<Running>,
    /// Geprüfter Mod und Ergebnis.
    report: Option<(PathBuf, Report)>,
}

fn wide(text: &str) -> egui::Button<'static> {
    egui::Button::new(text.to_string()).min_size(vec2(FOOTER_BUTTON, 0.0))
}

impl TestRun {
    pub fn poll(&mut self, ctx: &egui::Context, status: &mut Message) {
        let Some(r) = &self.running else { return };
        let Some(result) = r.job.poll() else {
            return ctx.request_repaint_after(std::time::Duration::from_millis(250));
        };
        let (name, root) = (r.name.clone(), r.root.clone());
        self.running = None;
        match result {
            Some(Ok(report)) => {
                let errors = report.entries.iter().filter(|e| e.severity == Severity::Error).count();
                status.ok(format!("TestRunner: {name} geprüft, {errors} Fehler und {} Warnung(en) erkannt", report.entries.len() - errors));
                self.report = Some((root, report));
            }
            Some(Err(Failure::Cancelled)) => status.ok("TestRunner abgebrochen"),
            Some(Err(Failure::Failed(e))) => status.fail(format!("TestRunner: {e}")),
            None => status.fail("TestRunner: Prüflauf abgestürzt"),
        }
    }

    fn start(&mut self, ctx: &egui::Context, map: &MapDocument) {
        let Some(m) = map.mod_data() else { return };
        let (root, programs, skip) = (m.root().to_path_buf(), self.programs.clone(), self.skip_gui);
        let line = Arc::new(Mutex::new("startet …".to_string()));
        let shared = line.clone();
        let work_root = root.clone();
        let job = Job::spawn("test-runner", ctx, move |_, _, cancel| test_runner::run(&programs, &work_root, skip, cancel, &shared));
        tracing::info!("TestRunner prüft {}", root.display());
        self.running = job.map(|job| Running { name: m.name(), root, job, line, started: std::time::Instant::now() });
        self.report = None;
    }

    /// Nachfrage bzw. Fortschritt in der Fußleiste. `false`: Es gibt nichts anzuzeigen.
    pub fn footer(&mut self, ui: &mut egui::Ui, map: &MapDocument, theme: &Theme) -> bool {
        if let Some(r) = &self.running {
            let line = r.line.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let seconds = r.started.elapsed().as_secs();
            let stopping = r.job.cancel.load(Ordering::Relaxed);
            ui.add(egui::Label::new(RichText::new(&line).weak().small()).truncate()).on_hover_text(&line);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("TestRunner prüft {} · {}:{:02}", r.name, seconds / 60, seconds % 60));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!stopping, wide("Abbrechen")).on_hover_text("Beendet auch den vom TestRunner geöffneten GIANTS Editor.").clicked() {
                        r.job.cancel.store(true, Ordering::Relaxed);
                    }
                });
            });
            return true;
        }
        if !self.ask {
            return false;
        }
        if self.skip_gui {
            ui.label("Der TestRunner läuft ohne GIANTS Editor. Die Prüfungen, die I3Ds im Editor laden, fallen weg.");
        } else {
            ui.label("Während der Prüfung öffnet sich der GIANTS Editor kurz und schließt sich wieder. Bei großen Mods dauert das einige Minuten.");
        }
        if map.is_modified() {
            let text = "Ungespeicherte Änderungen werden nicht mitgeprüft. Mit Strg+S vorher speichern.";
            ui.label(RichText::new(format!("{} {text}", icons::WARNING)).color(theme.warn.c()));
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.skip_gui, "Ohne GIANTS Editor").on_hover_text("Nichts öffnet sich, dafür ist die Prüfung nicht vollständig (Schalter --skipGuiPrograms).");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(wide(if map.is_modified() { "Trotzdem prüfen" } else { "Prüfen" }).fill(theme.accent.c())).clicked() {
                    self.ask = false;
                    self.start(ui.ctx(), map);
                }
                if ui.add(wide("Abbrechen")).clicked() {
                    self.ask = false;
                }
            });
        });
        true
    }

    /// Knopf „Mod prüfen“.
    pub fn button(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let ready = self.programs.runner.is_file();
        let r = ui
            .add_enabled(ready, wide("Mod prüfen…").fill(theme.accent.c()))
            .on_hover_text("Prüft den gespeicherten Mod mit dem GIANTS TestRunner wie für den ModHub.")
            .on_disabled_hover_text("Erst in den Einstellungen unter „Pfade“ die TestRunner_public.exe wählen (kostenloser Download im GDN).");
        if r.clicked() {
            self.ask = true;
        }
    }

    pub fn results(&self, ui: &mut egui::Ui, status: &mut Message, theme: &Theme) {
        let Some((root, r)) = &self.report else { return };
        let mut failed = None;
        group(ui, theme, &format!("TestRunner: {}", root.file_name().unwrap_or_default().to_string_lossy()), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (file, label, tip) in [(&r.html, "Bericht öffnen", "HTML-Bericht im Browser"), (&r.xml, "Rohdaten (XML)", "Bericht mit allen Angaben")] {
                    if let Some(f) = file {
                        if ui.button(label).on_hover_text(tip).clicked() {
                            failed = open_file(f).err();
                        }
                    }
                }
                if ui.button("Ordner").on_hover_text("Berichte und Log des Laufs").clicked() {
                    failed = open_file(&r.dir).err();
                }
            });
            if let Some(e) = &r.unreadable {
                ui.label(RichText::new(format!("{} Die Liste fehlt: {e}. Bitte den Bericht öffnen.", icons::WARNING)).color(theme.warn.c()));
            } else if r.entries.is_empty() {
                ui.label("Keine Fehler oder Warnungen im Bericht erkannt.");
            }
            ui.label(RichText::new("Die Liste liest den Bericht nach bestem Wissen aus. Maßgeblich ist der Bericht selbst.").weak().small());
            if r.without_editor {
                ui.label(RichText::new("Ohne GIANTS Editor geprüft, also nicht vollständig.").weak().small());
            }
            for (i, list) in r.entries.chunk_by(|a, b| a.module == b.module).enumerate() {
                let errors = list.iter().filter(|e| e.severity == Severity::Error).count();
                let name = if list[0].module.is_empty() { "Allgemein" } else { &list[0].module };
                let title = format!("{name}: {errors} Fehler, {} Warnung(en)", list.len() - errors);
                egui::CollapsingHeader::new(title).id_salt(("module", i)).default_open(errors > 0).show(ui, |ui| {
                    for e in list {
                        failed = finding(ui, theme, e.severity == Severity::Error, &e.text, e.file.as_deref(), root).or(failed.take());
                    }
                });
            }
        });
        if let Some(e) = failed {
            status.fail(format!("Datei öffnen: {e}"));
        }
    }

    #[cfg(test)]
    pub fn set_report(&mut self, root: PathBuf, report: Report) {
        self.report = Some((root, report));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::mod_data::report::ReportEntry;

    /// Sichtbare Texte der Ergebnisliste.
    fn shown(report: Report) -> String {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut run = TestRun::default();
        run.set_report("C:/mods/FS25_x".into(), report);
        let mut out = String::new();
        for _ in 0..2 {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(460.0, 900.0)));
            let full = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| run.results(ui, &mut Message::default(), &theme));
            let texts = full.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            });
            out = texts.collect::<Vec<_>>().join("\n");
        }
        out
    }

    #[test]
    fn results_are_grouped_and_an_unknown_report_is_not_called_clean() {
        let entry = |module: &str, severity, text: &str| ReportEntry { module: module.into(), severity, text: text.into(), file: None };
        let report = Report {
            entries: vec![entry("I3DCheck", Severity::Error, "kaputt"), entry("I3DCheck", Severity::Warning, "naja"), entry("MipMapCheck", Severity::Warning, "klein")],
            unreadable: None,
            xml: Some("C:/r.xml".into()),
            html: Some("C:/r.html".into()),
            dir: "C:/".into(),
            without_editor: true,
        };
        let text = shown(report.clone());
        for t in ["TestRunner: FS25_x", "I3DCheck: 1 Fehler, 1 Warnung(en)", "kaputt", "MipMapCheck: 0 Fehler, 1 Warnung(en)", "Bericht öffnen", "Ohne GIANTS Editor"] {
            assert!(text.contains(t), "{t} fehlt:\n{text}");
        }
        assert!(!text.contains("klein"), "Module ohne Fehler sind zugeklappt");
        let text = shown(Report { entries: Vec::new(), unreadable: Some("Zeile 1".into()), ..report });
        assert!(text.contains("Die Liste fehlt: Zeile 1") && !text.contains("Keine Fehler"), "{text}");
    }
}
