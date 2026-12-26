//! Window of the converter: overview, open questions one at a time, result.
use super::*;
use crate::dialog::{bar, dialog, Kind as Window};
use crate::panels::widgets::{group, section, FOOTER_BUTTON};
use crate::theme::Theme;
use eframe::egui::{self, vec2, RichText};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

/// Lines of the log to show.
#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Errors,
    /// Missing files that already have a replacement.
    Replaced,
    Check,
}

impl Filter {
    fn matches(self, line: &str) -> bool {
        let replaced = line.starts_with(t!("Error – "))
            && (line.contains(t!(", used instead: ")) || line.contains(t!("FS22 original copied")));
        match self {
            Self::All => true,
            Self::Errors => line.starts_with(t!("Error")) && !replaced,
            Self::Replaced => replaced,
            Self::Check => line.starts_with(t!("Check – ")) || line.starts_with(t!("Automatic")),
        }
    }
}

/// What a click in the window asks for.
#[derive(Default)]
struct Response {
    close: bool,
    open: Option<PathBuf>,
}

pub(crate) struct Dialog {
    catalog: catalog::Panel,
    old_data: Option<PathBuf>,
    source: PathBuf,
    plan: Arc<Plan>,
    materials: bool,
    /// Take the recommendation instead of asking.
    automatic: bool,
    log: Option<String>,
    filter: Filter,
    dest: Option<PathBuf>,
    selected: PathBuf,
    questions: Option<mpsc::Receiver<Question>>,
    question: Option<Question>,
    /// Marked answer of the open question.
    answer: usize,
    asked: usize,
    /// Switches the running conversion to automatic.
    auto: Arc<AtomicBool>,
    remember: bool,
    preference_status: String,
    pos: Option<egui::Pos2>,
    worker: Option<std::thread::JoinHandle<std::result::Result<String, String>>>,
}

fn weak(theme: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme.text_weak.c())
}

/// Option with an explanation below it.
fn option(ui: &mut egui::Ui, theme: &Theme, selected: bool, label: &str, recommended: bool, detail: &str) -> bool {
    let text = if recommended { t!("{label} (recommended)") } else { label.to_owned() };
    let clicked = ui.radio(selected, text).clicked();
    if !detail.is_empty() {
        let left = (ui.spacing().icon_width + ui.spacing().icon_spacing) as i8;
        ui.add_space(-4.0);
        egui::Frame::new().inner_margin(egui::Margin { left, bottom: 4, ..Default::default() }).show(ui, |ui| {
            ui.add(egui::Label::new(weak(theme, detail).small()).wrap());
        });
    }
    clicked
}

/// Buttons of the footer from right to left, the main action first.
fn footer(ui: &mut egui::Ui, buttons: impl FnOnce(&mut egui::Ui), left: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        buttons(ui);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), left);
    });
}

fn button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(vec2(FOOTER_BUTTON, 0.0)))
}

fn primary(ui: &mut egui::Ui, theme: &Theme, enabled: bool, text: &str) -> bool {
    ui.add_enabled(enabled, theme.primary_button(text).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked()
}

/// Footer below, scrolling content above.
fn page(ui: &mut egui::Ui, theme: &Theme, id: &str, bottom: impl FnOnce(&mut egui::Ui), body: impl FnOnce(&mut egui::Ui)) {
    egui::Panel::bottom(egui::Id::new(("fs22-footer", id))).frame(bar(theme)).show(ui, bottom);
    egui::ScrollArea::vertical().id_salt(("fs22-body", id)).auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            body(ui);
        });
    });
}

impl Dialog {
    pub(crate) fn new(input: &Path, desc: &Path) -> Result<Self> {
        let source = if input == desc { desc.parent().unwrap() } else { input };
        let plan = Plan::scan(desc)?;
        Ok(Self {
            catalog: Default::default(),
            old_data: None,
            source: source.into(),
            selected: plan.first().unwrap_or_default(),
            plan: plan.into(),
            materials: true,
            automatic: true,
            log: None,
            filter: Filter::All,
            dest: None,
            questions: None,
            question: None,
            answer: 0,
            asked: 0,
            auto: Default::default(),
            remember: false,
            preference_status: String::new(),
            pos: None,
            worker: None,
        })
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, paths: &PathConfig, fs22_dir: &Path, theme: &Theme) -> (bool, Option<PathBuf>) {
        self.poll();
        let old = self
            .old_data
            .get_or_insert_with(|| {
                if fs22_dir.as_os_str().is_empty() {
                    crate::config::detect_fs22(paths.data_dir.parent().unwrap_or(&paths.data_dir))
                } else {
                    fs22_dir.to_owned()
                }
                .join("data")
            })
            .clone();
        self.catalog.poll(&paths.data_dir, &old);
        if self.worker.is_some() || self.catalog.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let mut pos = self.pos;
        let size = vec2(560.0, 640.0);
        let title = t!("Convert FS22 mod for FS25");
        let (response, close) = dialog(ctx, "fs22-pack", title, size, &mut pos, Window::Modal { dim: true }, theme, |ui| {
            if self.question.is_some() {
                self.question_page(ui, theme);
                Response::default()
            } else if self.worker.is_some() {
                self.busy_page(ui, theme);
                Response::default()
            } else if self.log.is_some() {
                self.result_page(ui, theme)
            } else {
                self.start_page(ui, paths, &old, theme)
            }
        });
        self.pos = pos;
        let busy = self.worker.is_some();
        if close && busy {
            self.cancel();
        }
        ((close || response.close) && !busy, response.open)
    }

    fn poll(&mut self) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self.worker.take().unwrap().join().unwrap_or_else(|_| Err(t!("Conversion cancelled.").into()));
            self.questions = None;
            self.question = None;
            match result {
                Ok(report) => self.log = Some(report),
                Err(e) => {
                    self.dest = None;
                    // After a cancel the user wants back to the options.
                    self.log = (!e.ends_with(i18n::tr(replacements::CANCELLED))).then(|| t!("Error – {e}"));
                }
            }
        }
        if self.question.is_none() {
            self.question = self.questions.as_ref().and_then(|rx| rx.try_recv().ok());
            if let Some(q) = &self.question {
                self.answer = q.recommended;
                self.asked += 1;
                self.remember = false;
            }
        }
    }

    /// The conversion ends at its next question, nothing has been written by then.
    fn cancel(&mut self) {
        self.auto.store(false, Ordering::Relaxed);
        self.question = None;
        self.questions = None;
    }

    fn start(&mut self, paths: &PathConfig, old: &Path) {
        let name = suggested_name(&self.source.file_stem().unwrap_or_default().to_string_lossy());
        let picker = crate::file_dialog::FileDialog::new().set_title(t!("FS25 – choose new mod folder")).set_file_name(name.clone());
        let picked = match crate::background::dir("local") {
            Some(dir) => fs::create_dir_all(&dir).ok().map(|_| dir.join(name)),
            None => crate::file_dialog::with_dir(picker, self.source.parent().unwrap()).save_file(),
        };
        let Some(dest) = picked else { return };
        let (tx, rx) = mpsc::channel();
        let asker = Asker::new(tx, self.automatic);
        self.auto = asker.auto.clone();
        self.questions = Some(rx);
        self.asked = 0;
        self.dest = Some(dest.clone());
        let (plan, paths, old) = (self.plan.clone(), paths.clone(), old.to_owned());
        let (materials, catalog) = (self.materials, self.catalog.index());
        self.worker = Some(std::thread::spawn(move || {
            plan.convert_to(&dest, &paths, &old, materials, Some(&asker), Choice::Keep, catalog.as_deref()).map_err(|e| e.to_string())
        }));
    }

    fn start_page(&mut self, ui: &mut egui::Ui, paths: &PathConfig, old: &Path, theme: &Theme) -> Response {
        let mut response = Response::default();
        let mut start = false;
        let ready = !self.catalog.busy() && self.plan.errors.is_empty();
        let hint = if !self.plan.errors.is_empty() {
            t!("Error in the mod, conversion not possible").to_owned()
        } else {
            self.catalog.progress().unwrap_or_default()
        };
        page(
            ui,
            theme,
            "start",
            |ui| {
                footer(
                    ui,
                    |ui| {
                        start = primary(ui, theme, ready, t!("Convert …"));
                        response.close = button(ui, t!("Cancel")).clicked();
                    },
                    |ui| {
                        ui.add(egui::Label::new(weak(theme, hint).small()).truncate());
                    },
                )
            },
            |ui| {
                self.contents(ui, theme);
                if !self.plan.scripts.is_empty() {
                    group(ui, theme, t!("Custom scripts (Lua)"), |ui| self.scripts(ui, theme));
                }
                group(ui, theme, t!("Missing and unclear parts"), |ui| {
                    let auto = t!("Always takes the recommendation. All decisions are listed in the report afterwards.");
                    if option(ui, theme, self.automatic, t!("Decide automatically"), true, auto) {
                        self.automatic = true;
                    }
                    let ask = t!("Asks about every unclear spot. The recommendation is preselected.");
                    if option(ui, theme, !self.automatic, t!("Decide yourself"), false, ask) {
                        self.automatic = false;
                    }
                });
                section(ui, "fs22-advanced", t!("Advanced"), false, |ui| {
                    ui.checkbox(&mut self.materials, t!("Convert materials and colors"))
                        .on_hover_text(t!("Converts vehicle shaders and color areas to the FS25 material system. Without conversion, colors or whole parts are missing."));
                    self.catalog.ui(ui, &paths.data_dir, old);
                    ui.horizontal(|ui| {
                        if ui.button(t!("Reset remembered answers")).clicked() {
                            self.preference_status = match replacements::reset_choices() {
                                Ok(()) => t!("Reset##done").into(),
                                Err(e) => e.to_string(),
                            };
                        }
                        ui.small(&self.preference_status);
                    });
                });
            },
        );
        if start {
            self.start(paths, old);
        }
        response
    }

    fn contents(&self, ui: &mut egui::Ui, theme: &Theme) {
        let plan = &self.plan;
        group(ui, theme, "Mod", |ui| {
            let name = self.source.file_name().unwrap_or_default().to_string_lossy();
            ui.label(name).on_hover_text(self.source.display().to_string());
            let counts = [(Kind::Vehicle, t!("Vehicles and implements")), (Kind::Building, t!("Building")), (Kind::Map, t!("Maps"))]
                .into_iter()
                .map(|(kind, text)| (plan.jobs.values().flatten().filter(|e| e.kind == kind).count(), text))
                .filter(|(n, _)| *n > 0)
                .map(|(n, text)| format!("{text}: {n}"))
                .chain([t!("Models: {}", plan.jobs.len())])
                .collect::<Vec<_>>();
            ui.label(weak(theme, counts.join(" · ")));
            for error in &plan.errors {
                ui.colored_label(theme.error.c(), error);
            }
            if !plan.notes.is_empty() {
                section(ui, "fs22-notes", t!("Notes ({})", plan.notes.len()), false, |ui| {
                    for note in &plan.notes {
                        ui.colored_label(theme.warn.c(), note);
                    }
                });
            }
            section(ui, "fs22-files", t!("Show files"), false, |ui| {
                for (scene, entries) in &plan.jobs {
                    ui.label(scene.display().to_string());
                    for e in entries {
                        ui.label(weak(theme, format!("    {} · {}", e.path.display(), e.class)));
                    }
                }
            });
        });
    }

    fn scripts(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        for s in &self.plan.scripts {
            let (state, color) = match (s.replaced, self.plan.keep_scripts) {
                (true, _) => (t!("will be replaced"), theme.text_weak),
                (_, true) => (t!("stays active"), theme.error),
                _ => (t!("will be disabled"), theme.warn),
            };
            ui.horizontal(|ui| {
                ui.label(s.path.rsplit('/').next().unwrap_or(&s.path)).on_hover_text(&s.path);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(state).color(color.c()));
                });
            });
            ui.add(egui::Label::new(weak(theme, &s.role).small()).wrap());
        }
        if self.plan.scripts.iter().any(|s| !s.replaced) {
            let mut off = !self.plan.keep_scripts;
            let hint = t!("FS22 scripts usually do not work in FS25 and can block loading. When disabled, the mod shows up in the game and only the extra functions are missing. The files stay in the mod.");
            if ui.checkbox(&mut off, t!("Disable scripts so the mod shows up in the game")).on_hover_text(hint).changed() {
                Arc::make_mut(&mut self.plan).keep_scripts = !off;
            }
        }
    }

    fn question_page(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let Some(q) = &self.question else { return };
        let (mut next, mut rest, mut cancel) = (false, false, false);
        page(
            ui,
            theme,
            "question",
            |ui| {
                footer(
                    ui,
                    |ui| {
                        next = primary(ui, theme, true, t!("Continue"));
                        rest = button(ui, t!("Rest automatically"))
                            .on_hover_text(t!("Applies this answer and uses the recommendation for all further questions."))
                            .clicked();
                        cancel = button(ui, t!("Cancel")).clicked();
                    },
                    |ui| {
                        if q.storable {
                            ui.checkbox(&mut self.remember, t!("Remember answer"))
                                .on_hover_text(t!("Also applies to other mods if the same file is missing and the same options exist."));
                        }
                    },
                )
            },
            |ui| {
                group(ui, theme, &t!("Question {} · {}", self.asked, q.title), |ui| {
                    ui.add(egui::Label::new(weak(theme, &q.detail)).wrap());
                });
                group(ui, theme, t!("What should happen?"), |ui| {
                    for (i, a) in q.answers.iter().enumerate() {
                        if option(ui, theme, self.answer == i, &a.label, i == q.recommended, &a.detail) {
                            self.answer = i;
                        }
                    }
                });
            },
        );
        next |= ui.input(|i| i.key_pressed(egui::Key::Enter));
        if cancel {
            self.cancel();
        } else if next || rest {
            // Before the reply: the next question may follow at once.
            self.auto.store(rest, Ordering::Relaxed);
            let _ = q.reply.send((self.answer, self.remember));
            self.question = None;
        }
        ui.ctx().request_repaint();
    }

    fn busy_page(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let hint = if self.questions.is_some() { t!("Converting …") } else { t!("Finishing conversion …") };
        page(ui, theme, "busy", |ui| footer(ui, |_| {}, |ui| { ui.label(weak(theme, hint).small()); }), |ui| {
            ui.add_space(ui.available_height() * 0.4);
            ui.vertical_centered(|ui| {
                ui.add(egui::Spinner::new().size(32.0));
                ui.label(hint);
            });
        });
    }

    fn result_page(&mut self, ui: &mut egui::Ui, theme: &Theme) -> Response {
        let mut response = Response::default();
        let Some(log) = &self.log else { return response };
        let done = self.dest.clone();
        let (mut back, mut open) = (false, false);
        page(
            ui,
            theme,
            "result",
            |ui| {
                footer(
                    ui,
                    |ui| {
                        if done.is_some() {
                            if primary(ui, theme, true, t!("Open scene")) {
                                open = true;
                            }
                        } else {
                            back = primary(ui, theme, true, t!("Back"));
                        }
                        response.close |= button(ui, t!("Close")).clicked();
                        if button(ui, t!("Copy")).on_hover_text(t!("Copies the whole report.")).clicked() {
                            ui.ctx().copy_text(log.clone());
                        }
                    },
                    |_| {},
                )
            },
            |ui| {
                let count = |f: Filter| log.lines().filter(|l| f.matches(l)).count();
                group(ui, theme, if done.is_some() { t!("Mod converted") } else { t!("Conversion failed") }, |ui| {
                    let Some(dest) = &done else {
                        ui.label(t!("The mod was not written. The cause is at the end of the report."));
                        return;
                    };
                    ui.add(egui::Label::new(dest.display().to_string()).wrap());
                    ui.horizontal(|ui| {
                        ui.label(weak(theme, t!("Open afterwards")));
                        egui::ComboBox::from_id_salt("fs22-scene")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(self.selected.display().to_string())
                            .show_ui(ui, |ui| {
                                for path in self.plan.jobs.keys() {
                                    ui.selectable_value(&mut self.selected, path.clone(), path.display().to_string());
                                }
                            });
                    });
                });
                group(ui, theme, t!("Report"), |ui| {
                    ui.horizontal(|ui| {
                        for (filter, text) in [
                            (Filter::All, t!("Everything").to_owned()),
                            (Filter::Errors, t!("Errors ({})", count(Filter::Errors))),
                            (Filter::Replaced, t!("Replaced ({})", count(Filter::Replaced))),
                            (Filter::Check, t!("Check in the game ({})", count(Filter::Check))),
                        ] {
                            ui.selectable_value(&mut self.filter, filter, text);
                        }
                    });
                    // Errors stand out from the rest of the long log.
                    let mut job = egui::text::LayoutJob::default();
                    let font = egui::FontId::monospace(egui::TextStyle::Small.resolve(ui.style()).size);
                    for line in log.split_inclusive('\n').filter(|l| self.filter.matches(l)) {
                        let color = if Filter::Errors.matches(line) { theme.error.c() } else { theme.text.c() };
                        job.append(line, 0.0, egui::TextFormat::simple(font.clone(), color));
                    }
                    job.wrap.max_width = ui.available_width();
                    ui.add(egui::Label::new(job).selectable(true));
                });
            },
        );
        if let Some(dest) = done.filter(|_| open) {
            response.open = Some(dest.join(&self.selected));
            response.close = true;
        }
        if back {
            self.log = None;
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_files_are_not_listed_as_errors() {
        let copied = "Error – $data/a.ogg is missing in FS25, FS22 original copied → a.ogg.";
        let other = "Error – $data/a.i3d is missing in FS25, used instead: $data/b.i3d.";
        let open = "Error – $data/a.i3d is missing in FS25, no replacement found, original path is kept.";
        for (line, replaced) in [(copied, true), (other, true), (open, false)] {
            assert_eq!(Filter::Replaced.matches(line), replaced);
            assert_eq!(Filter::Errors.matches(line), !replaced);
        }
    }
}
