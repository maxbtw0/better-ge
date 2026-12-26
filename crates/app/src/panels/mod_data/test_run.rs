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
                status.ok(t!("TestRunner: {name} checked, {errors} errors and {} warning(s) detected", report.entries.len() - errors));
                self.report = Some((root, report));
            }
            Some(Err(Failure::Cancelled)) => status.ok(t!("TestRunner cancelled")),
            Some(Err(Failure::Failed(e))) => status.fail(t!("TestRunner: {e}")),
            None => status.fail(t!("TestRunner: check run crashed")),
        }
    }

    fn start(&mut self, ctx: &egui::Context, map: &MapDocument) {
        let Some(m) = map.mod_data() else { return };
        let (root, programs, skip) = (m.root().to_path_buf(), self.programs.clone(), self.skip_gui);
        let line = Arc::new(Mutex::new(t!("starting …").to_string()));
        let shared = line.clone();
        let work_root = root.clone();
        let job = Job::spawn("test-runner", ctx, move |_, _, cancel| test_runner::run(&programs, &work_root, skip, cancel, &shared));
        tracing::info!("{}", t!("TestRunner is checking {}", root.display()));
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
                ui.label(t!("TestRunner is checking {} · {}:{:02}", r.name, seconds / 60, seconds % 60));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!stopping, wide(t!("Cancel"))).on_hover_text(t!("Also closes the GIANTS Editor opened by the TestRunner.")).clicked() {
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
            ui.label(t!("The TestRunner runs without the GIANTS Editor. The checks that load I3Ds in the editor are skipped."));
        } else {
            ui.label(t!("During the check the GIANTS Editor opens briefly and closes again. With large mods this takes a few minutes."));
        }
        if map.is_modified() {
            let text = t!("Unsaved changes are not checked. Save with Ctrl+S first.");
            ui.label(RichText::new(format!("{} {text}", icons::WARNING)).color(theme.warn.c()));
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.skip_gui, t!("Without GIANTS Editor")).on_hover_text(t!("Nothing opens, but the check is not complete (switch --skipGuiPrograms)."));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme.primary_button(if map.is_modified() { t!("Check anyway") } else { t!("Check") }).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                    self.ask = false;
                    self.start(ui.ctx(), map);
                }
                if ui.add(wide(t!("Cancel"))).clicked() {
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
            .add_enabled(ready, theme.primary_button(t!("Check mod…")).min_size(vec2(FOOTER_BUTTON, 0.0)))
            .on_hover_text(t!("Checks the saved mod with the GIANTS TestRunner, as for the ModHub."))
            .on_disabled_hover_text(t!("First choose the TestRunner_public.exe in the settings under “Paths” (free download from the GDN)."));
        if r.clicked() {
            self.ask = true;
        }
    }

    pub fn results(&self, ui: &mut egui::Ui, status: &mut Message, theme: &Theme) {
        let Some((root, r)) = &self.report else { return };
        let mut failed = None;
        group(ui, theme, &t!("TestRunner: {}", root.file_name().unwrap_or_default().to_string_lossy()), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (file, label, tip) in [(&r.html, t!("Open report"), t!("HTML report in the browser")), (&r.xml, t!("Raw data (XML)"), t!("Report with all details"))] {
                    if let Some(f) = file {
                        if ui.button(label).on_hover_text(tip).clicked() {
                            failed = open_file(f).err();
                        }
                    }
                }
                if ui.button(t!("Folder")).on_hover_text(t!("Reports and log of the run")).clicked() {
                    failed = open_file(&r.dir).err();
                }
            });
            if let Some(e) = &r.unreadable {
                ui.label(RichText::new(t!("{} The list is missing: {e}. Please open the report.", icons::WARNING)).color(theme.warn.c()));
            } else if r.entries.is_empty() {
                ui.label(t!("No errors or warnings detected in the report."));
            }
            ui.label(RichText::new(t!("Summary. All details and explanations are in the report.")).weak().small());
            if r.without_editor {
                ui.label(RichText::new(t!("Checked without the GIANTS Editor, so not complete.")).weak().small());
            }
            for (i, list) in r.entries.chunk_by(|a, b| a.module == b.module).enumerate() {
                let errors = list.iter().filter(|e| e.severity == Severity::Error).count();
                let name = if list[0].module.is_empty() { t!("General") } else { &list[0].module };
                let title = t!("{name}: {errors} errors, {} warning(s)", list.len() - errors);
                egui::CollapsingHeader::new(title).id_salt(("module", i)).default_open(errors > 0).show(ui, |ui| {
                    for e in list {
                        failed = finding(ui, theme, e.severity == Severity::Error, &e.text, e.file.as_deref(), root).or(failed.take());
                    }
                });
            }
        });
        if let Some(e) = failed {
            status.fail(t!("Open file: {e}"));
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
        for t in ["TestRunner: FS25_x", "I3DCheck: 1 errors, 1 warning(s)", "kaputt", "MipMapCheck: 0 errors, 1 warning(s)", "Open report", "Checked without the GIANTS Editor"] {
            assert!(text.contains(t), "{t} fehlt:\n{text}");
        }
        assert!(!text.contains("klein"), "Module ohne Fehler sind zugeklappt");
        let text = shown(Report { entries: Vec::new(), unreadable: Some("Zeile 1".into()), ..report });
        assert!(text.contains("The list is missing: Zeile 1") && !text.contains("No errors"), "{text}");
    }
}
