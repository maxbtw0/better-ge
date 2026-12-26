//! Dialog „Modell importieren“ für glTF/GLB, FBX und OBJ (Crate `model_import`). Lesen und Umrechnen laufen im
//! Hintergrund, eingefügt wird in einem Undo-Schritt.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, vec2};
use model_import::{Model, Options, Placement, Prepared, Summary, Target};
use scene::glam::Vec3;
use scene::MapDocument;
use serde::{Deserialize, Serialize};

use crate::dialog::{bar, dialog, Kind};
use crate::panels::widgets::{form_row, group, Background, Message, FOOTER_BUTTON};
use crate::theme::Theme;

const LABEL: f32 = 130.0;
const SIZES: [u32; 5] = [512, 1024, 2048, 4096, 8192];

/// Eingaben, die beim nächsten Import wieder gelten. Skalierung, Hochachse und Normal-Map-Format gehören zur Datei.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportSettings {
    pub textures: bool,
    pub max_texture: u32,
    pub lights: bool,
    pub cameras: bool,
    /// In der Bildmitte statt an den Koordinaten der Datei einfügen.
    pub at_view: bool,
}

impl Default for ImportSettings {
    fn default() -> Self {
        let o = Options::default();
        Self { textures: o.textures, max_texture: o.max_texture, lights: o.lights, cameras: o.cameras, at_view: true }
    }
}

pub struct Dialog {
    file: PathBuf,
    options: Options,
    at_view: bool,
    model: Background<Result<(Arc<Model>, Summary), String>>,
    job: Option<Receiver<Result<Prepared, String>>>,
    status: Message,
    pos: Option<egui::Pos2>,
}

pub enum Action {
    Close,
    /// Eingefügt; die Einstellungen sollen gespeichert werden.
    Done,
}

impl Dialog {
    pub fn new(file: PathBuf, settings: &ImportSettings) -> Self {
        let mut model = Background::default();
        let path = file.clone();
        model.start("model-read", move || {
            let read = std::panic::catch_unwind(|| model_import::read(&path).map_err(|e| e.to_string()));
            let model = read.unwrap_or_else(|_| Err(t!("The file is damaged").into()))?;
            let summary = model.summary();
            Ok((Arc::new(model), summary))
        });
        let ImportSettings { textures, max_texture, lights, cameras, at_view } = *settings;
        let options = Options { textures, max_texture, lights, cameras, ..Default::default() };
        Self { file, options, at_view, model, job: None, status: Message::default(), pos: None }
    }

    pub fn settings(&self) -> ImportSettings {
        let Options { textures, max_texture, lights, cameras, .. } = self.options;
        ImportSettings { textures, max_texture, lights, cameras, at_view: self.at_view }
    }

    /// Was dem Import noch im Weg steht.
    fn problem(&self, saved: bool) -> Option<String> {
        match self.model.get().as_deref() {
            None => Some(t!("Reading file …").into()),
            Some(Err(_)) => Some(t!("File cannot be read").into()),
            Some(Ok((_, s))) if s.images > 0 && self.options.textures && !saved => {
                Some(t!("Please save the map first for the textures").into())
            }
            Some(Ok(_)) => None,
        }
    }

    fn start(&mut self, map: &MapDocument) {
        let Some(model) = self.model.get().and_then(|m| m.as_ref().as_ref().ok().map(|(m, _)| m.clone())) else { return };
        let (options, target) = (self.options.clone(), Target::of(map));
        let (tx, rx) = channel();
        self.status = Message::default();
        let spawned = std::thread::Builder::new().name("model-prepare".into()).spawn(move || {
            let _ = tx.send(model_import::prepare(&model, &options, &target).map_err(|e| e.to_string()));
        });
        match spawned {
            Ok(_) => self.job = Some(rx),
            Err(e) => self.status.fail(e.to_string()),
        }
    }

    fn finish(&mut self, map: &mut MapDocument, prepared: Prepared, center: Vec3) -> bool {
        let placement = if self.at_view { Placement::At(center) } else { Placement::File };
        match model_import::insert(map, prepared, placement) {
            Ok(r) => {
                r.warnings.iter().for_each(|w| tracing::warn!("{w}"));
                tracing::info!(success = true, "{}", t!("{} object(s) with {} triangles, {} material(s) and {} texture(s) imported: {}", r.objects, r.triangles, r.materials, r.textures, self.file.display()));
                true
            }
            Err(e) => {
                self.status.fail(t!("Not imported: {e}"));
                false
            }
        }
    }

    /// `center`: Punkt in der Bildmitte.
    pub fn show(&mut self, ctx: &egui::Context, map: &mut MapDocument, center: impl FnOnce() -> Vec3, theme: &Theme) -> Option<Action> {
        self.model.poll(ctx);
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(result) => {
                    self.job = None;
                    match result {
                        Ok(prepared) => {
                            if self.finish(map, prepared, center()) {
                                return Some(Action::Done);
                            }
                        }
                        Err(e) => self.status.fail(t!("Not imported: {e}")),
                    }
                }
                Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
                Err(TryRecvError::Disconnected) => {
                    self.job = None;
                    self.status.fail(t!("Import cancelled: the model could not be converted"));
                }
            }
        }
        let mut pos = self.pos;
        let (cancel, close) = dialog(ctx, "model-import", t!("Import model"), vec2(460.0, 620.0), &mut pos, Kind::Modal { dim: true }, theme, |ui| self.content(ui, map, theme));
        self.pos = pos;
        ((cancel || close) && self.job.is_none()).then_some(Action::Close)
    }

    fn content(&mut self, ui: &mut egui::Ui, map: &MapDocument, theme: &Theme) -> bool {
        let mut cancel = false;
        egui::Panel::bottom(egui::Id::new("model-import-footer")).frame(bar(theme)).show(ui, |ui| cancel = self.footer(ui, map, theme));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.add_enabled_ui(self.job.is_none(), |ui| self.form(ui, theme));
            });
        });
        cancel
    }

    fn form(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let model = self.model.get();
        let error = model.as_deref().and_then(|m| m.as_ref().err());
        let model = model.as_deref().and_then(|m| m.as_ref().ok());
        let s = model.map(|(_, s)| *s).unwrap_or_default();
        let o = &mut self.options;
        let weak = |text: String| egui::RichText::new(text).color(theme.text_weak.c());

        group(ui, theme, t!("File"), |ui| {
            let name = self.file.file_name().unwrap_or_default().to_string_lossy();
            ui.add(egui::Label::new(name).truncate()).on_hover_text(self.file.display().to_string());
            if let Some(e) = error {
                ui.add(egui::Label::new(egui::RichText::new(e).color(theme.error.c())).wrap());
            }
            let Some((model, _)) = model else { return };
            ui.label(weak(t!("{} object(s), {} triangles, {} material(s), {} image(s)", s.objects, s.triangles, s.materials, s.images)));
            for w in &model.warnings {
                ui.add(egui::Label::new(egui::RichText::new(w).small().color(theme.text_weak.c())).truncate()).on_hover_text(w);
            }
        });
        group(ui, theme, t!("Size and orientation"), |ui| {
            form_row(ui, LABEL, t!("Scale"), t!("Additional factor in case the model has the wrong size. It becomes part of the geometry, the objects keep scale 1."), |ui| {
                let size = [ui.available_width(), ui.spacing().interact_size.y];
                let speed = o.scale as f64 * 0.01;
                ui.add_sized(size, egui::DragValue::new(&mut o.scale).range(0.0001..=10000.0).speed(speed).max_decimals(4));
            });
            form_row(ui, LABEL, t!("Result (m)"), t!("Width × height × depth"), |ui| {
                let v = if o.z_up { Vec3::new(s.size.x, s.size.z, s.size.y) } else { s.size } * o.scale;
                ui.label(weak(if model.is_some() { format!("{:.2} × {:.2} × {:.2}", v.x, v.y, v.z).replace('.', ",") } else { "–".into() }));
            });
            ui.add_enabled_ui(!model_import::has_known_axes(&self.file), |ui| {
                form_row(ui, LABEL, t!("Up axis"), t!("glTF and FBX store it in the file. OBJ does not: if the model lies on its side, use Z."), |ui| {
                    combo(ui, "model-up", &mut o.z_up, &[(false, "Y"), (true, "Z")]);
                });
            });
            form_row(ui, LABEL, t!("Position"), t!("View center: the model stands on the point in the middle of the view."), |ui| {
                combo(ui, "model-place", &mut self.at_view, &[(true, t!("View center")), (false, t!("Coordinates of the file"))]);
            });
        });
        group(ui, theme, t!("Textures"), |ui| {
            ui.checkbox(&mut o.textures, t!("Import textures"))
                .on_hover_text(t!("Converts the images to DDS and puts them under assets next to the map. Without textures the material colors remain."));
            ui.add_enabled_ui(o.textures, |ui| {
                form_row(ui, LABEL, t!("Largest edge"), t!("Larger images are scaled down. This saves graphics memory in the game."), |ui| {
                    let sizes = SIZES.map(|v| (v, t!("{v} pixels")));
                    let sizes: Vec<(u32, &str)> = sizes.iter().map(|(v, t)| (*v, t.as_str())).collect();
                    combo(ui, "model-texture", &mut o.max_texture, &sizes);
                });
                ui.checkbox(&mut o.directx_normals, t!("Normal maps in DirectX format"))
                    .on_hover_text(t!("Flips the green channel. Needed if dents look like bumps, for example with models made for Unreal Engine."));
            });
        });
        group(ui, theme, t!("Other content"), |ui| {
            ui.add_enabled_ui(s.lights > 0, |ui| ui.checkbox(&mut o.lights, t!("Lights ({})", s.lights)).on_hover_text(t!("Type, color and range. Every program measures brightness differently, so it is not imported.")));
            ui.add_enabled_ui(s.cameras > 0, |ui| ui.checkbox(&mut o.cameras, t!("Cameras ({})", s.cameras)));
        });
    }

    fn footer(&mut self, ui: &mut egui::Ui, map: &MapDocument, theme: &Theme) -> bool {
        let problem = self.problem(map.path().is_some());
        let running = self.job.is_some();
        let mut cancel = false;
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = theme.primary_button(t!("Import")).min_size(vec2(FOOTER_BUTTON, 0.0));
            if ui.add_enabled(problem.is_none() && !running, button).clicked() {
                self.start(map);
            }
            cancel = ui.add_enabled(!running, egui::Button::new(t!("Cancel")).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let hint = if running { t!("Converting model …").into() } else { problem.unwrap_or_default() };
                self.status.show_in_footer(ui, theme, &hint);
            });
        });
        cancel
    }
}

fn combo<T: PartialEq + Copy>(ui: &mut egui::Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let text = options.iter().find(|o| o.0 == *value).map_or("", |o| o.1);
    egui::ComboBox::from_id_salt(id).width(ui.available_width()).selected_text(text).show_ui(ui, |ui| {
        for (v, label) in options {
            ui.selectable_value(value, *v, *label);
        }
    });
}

/// Erstes ins Fenster gezogene Modell.
pub fn dropped(ctx: &egui::Context) -> Option<PathBuf> {
    ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).find(|p: &PathBuf| model_import::is_model(Path::new(p))))
}
