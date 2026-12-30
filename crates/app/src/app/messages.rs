//! Rückfragen, Fehlermeldungen und die Hilfefenster des Hauptfensters.

use super::*;
use crate::dialog::{button, info_window, message, primary, prompt};
use crate::panels::widgets::group;
use crate::theme::Theme;

/// Breite der Tastenspalte in „Steuerung“.
const KEYS: f32 = 200.0;
const LOGO: f32 = 72.0;

pub(super) struct ErrorDialog {
    pub(super) text: String,
    details: Option<String>,
}

impl From<String> for ErrorDialog {
    fn from(text: String) -> Self {
        Self { text, details: None }
    }
}

impl ErrorDialog {
    pub(super) fn load(path: &Path, error: &SceneError) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let cause = match error {
            SceneError::Parse { .. } => t!("The XML is invalid or incomplete. Check the I3D file or restore a backup.").to_owned(),
            SceneError::Shapes { path, source: shapes::Error::Io(e) } if e.kind() == std::io::ErrorKind::NotFound =>
                t!("Missing shapes file. Check the reference in the I3D or restore the file here:\n{}", path.display()),
            SceneError::Shapes { path, .. } => t!("Could not read the shapes file:\n{}", path.display()),
            SceneError::Io { source, .. } => source.to_string(),
            _ => error.to_string(),
        };
        Self { text: t!("Could not open scene “{name}”.\n\n{cause}"), details: Some(error.to_string()) }
    }
}

enum Answer {
    Primary,
    Other,
    Cancel,
}

/// Fußleiste „Abbrechen, Nebenaktion, Hauptaktion“.
fn answers(ui: &mut egui::Ui, theme: &Theme, main: &str, other: &str) -> Option<Answer> {
    let main = primary(ui, theme, true, main);
    let other = button(ui, other);
    let cancel = button(ui, t!("Cancel"));
    if main {
        Some(Answer::Primary)
    } else if other {
        Some(Answer::Other)
    } else {
        cancel.then_some(Answer::Cancel)
    }
}

fn controls_group(ui: &mut egui::Ui, theme: &Theme, title: &str, rows: &[(String, &str)]) {
    group(ui, theme, title, |ui| {
        for (keys, action) in rows {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(KEYS, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(KEYS);
                    ui.label(RichText::new(keys).color(theme.text_strong.c()));
                });
                ui.add(egui::Label::new(RichText::new(*action).color(theme.text_weak.c())).wrap());
            });
        }
    });
}

/// App-Logo in der Größe, in der es gezeichnet wird: Von 512 px herunterskaliert würde die GPU Kanten auslassen.
fn logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let px = (LOGO * ctx.pixels_per_point()).round().max(1.0) as usize;
    let id = egui::Id::new(("about-logo", px));
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon/betterGE.png")).ok()?;
    let texture = ctx.load_texture("about-logo", shrink(&icon, px), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

/// Verkleinert auf `size`² Pixel; jeder Zielpixel mittelt seine Fläche (mit vormultipliziertem Alpha).
fn shrink(icon: &egui::IconData, size: usize) -> egui::ColorImage {
    let (w, h) = (icon.width as usize, icon.height as usize);
    let span = |i: usize, n: usize| (i * n / size)..((i + 1) * n / size).max(i * n / size + 1).min(n);
    let mut pixels = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut count) = ([0u32; 4], 0);
            for sy in span(y, h) {
                for sx in span(x, w) {
                    let i = (sy * w + sx) * 4;
                    let p = &icon.rgba[i..i + 4];
                    let c = egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]).to_array();
                    (0..4).for_each(|k| sum[k] += c[k] as u32);
                    count += 1;
                }
            }
            let [r, g, b, a] = sum.map(|v| (v / count.max(1)) as u8);
            pixels.push(egui::Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    egui::ColorImage::new([size, size], pixels)
}

impl BetterGeApp {
    /// ZIP oder modDesc.xml öffnen; bei FS22-Mods erst nach der Rückfrage.
    pub(super) fn open_mod(&mut self, ctx: &egui::Context, path: &Path) {
        match mod_project::begin(path, &self.config.paths()) {
            Ok(mod_project::Begin::Scene(scene)) => self.open_mod_scene(ctx, Ok(scene)),
            Ok(mod_project::Begin::Fs22(found)) => self.confirm = Some(Confirm::Fs22(found)),
            Err(e) => self.error_dialog = Some(e.to_string().into()),
        }
    }

    fn open_mod_scene(&mut self, ctx: &egui::Context, scene: mod_project::Result<Option<PathBuf>>) {
        match scene {
            Ok(Some(scene)) => self.request(ctx, PendingAction::Open(Some(scene))),
            Ok(None) => {}
            Err(e) => self.error_dialog = Some(e.to_string().into()),
        }
    }

    pub(super) fn show_confirm(&mut self, ctx: &egui::Context) {
        match self.confirm.take() {
            Some(Confirm::Unsaved(action)) => self.confirm_unsaved(ctx, action),
            Some(Confirm::Fs22(found)) => self.confirm_fs22(ctx, found),
            None => {}
        }
    }

    fn confirm_unsaved(&mut self, ctx: &egui::Context, action: PendingAction) {
        let theme = &self.panels.theme;
        let name = self.panels.open.as_ref().and_then(|o| o.map.path()).and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned());
        let map_dirty = self.is_modified() || self.environment_dirty();
        // Skripte bleiben beim Wechsel der Map offen, nur beim Beenden gehen sie verloren.
        let scripts = if action == PendingAction::Close { self.panels.script_editor.unsaved() } else { 0 };
        let body = |ui: &mut egui::Ui| {
            message(ui, icons::WARNING, theme.warn.c(), t!("Save changes?"), theme, |ui| {
                if map_dirty {
                    ui.label(t!("“{}” has been changed.", name.unwrap_or_else(|| t!("Untitled").into())));
                }
                if scripts > 0 {
                    ui.label(t!("{scripts} script(s) changed in the script editor."));
                }
                ui.label(RichText::new(t!("Without saving, the changes are lost.")).color(theme.text_weak.c()));
            });
        };
        let (answer, close) = prompt(ctx, "confirm-unsaved", t!("Unsaved changes"), 440.0, theme, body, |ui| answers(ui, theme, t!("Save"), t!("Discard")));
        match answer.or(close.then_some(Answer::Cancel)) {
            Some(Answer::Primary) => {
                let saved = if scripts > 0 { self.panels.script_editor.save_all() } else { Ok(()) };
                if let Err(e) = saved {
                    self.error_dialog = Some(e.into());
                } else if (!self.is_modified() || self.save(false)) && self.save_environment() {
                    self.perform(ctx, action);
                }
            }
            Some(Answer::Other) => self.perform(ctx, action),
            Some(Answer::Cancel) => {}
            None => self.confirm = Some(Confirm::Unsaved(action)),
        }
    }

    fn confirm_fs22(&mut self, ctx: &egui::Context, found: mod_project::Fs22Mod) {
        let theme = &self.panels.theme;
        let body = |ui: &mut egui::Ui| {
            message(ui, icons::PACKAGE, theme.accent_text(), t!("Convert to an FS25 mod?"), theme, |ui| {
                ui.label(t!("This mod was made for FS22 (descVersion {}).", found.version));
                ui.label(RichText::new(t!("Converting first shows the content and a preview.")).color(theme.text_weak.c()));
            });
        };
        let (answer, close) = prompt(ctx, "confirm-fs22", t!("FS22 mod detected"), 460.0, theme, body, |ui| answers(ui, theme, t!("Convert…"), t!("Open unchanged")));
        match answer.or(close.then_some(Answer::Cancel)) {
            Some(Answer::Primary) => match found.convert() {
                Ok(dialog) => self.conversion = Some(dialog),
                Err(e) => self.error_dialog = Some(e.to_string().into()),
            },
            Some(Answer::Other) => self.open_mod_scene(ctx, found.scene()),
            Some(Answer::Cancel) => {}
            None => self.confirm = Some(Confirm::Fs22(found)),
        }
    }

    pub(super) fn show_error(&mut self, ctx: &egui::Context) {
        let Some(ErrorDialog { text, details }) = &self.error_dialog else { return };
        let theme = &self.panels.theme;
        let height = ctx.content_rect().height() * 0.6;
        let body = |ui: &mut egui::Ui| {
            message(ui, icons::X_CIRCLE, theme.error.c(), "", theme, |ui| {
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                    if let Some(details) = details {
                        ui.collapsing(t!("Technical details"), |ui| {
                            ui.add(egui::Label::new(details).wrap().selectable(true));
                        });
                    }
                });
            });
        };
        let (ok, close) = prompt(ctx, "error-message", t!("Error"), 480.0, theme, body, |ui| primary(ui, theme, true, "OK"));
        if ok || close {
            self.error_dialog = None;
        }
    }

    pub(super) fn show_save_workspace(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.save_dialog.take() else { return };
        let theme = &self.panels.theme;
        let reserved = |name: &str| Preset::by_name(name.trim()).is_some();
        // Der Name wird im Inhalt geändert, die Fußleiste prüft den Stand davor.
        let valid = self.save_dialog_valid(&name);
        let mut enter = false;
        let body = |ui: &mut egui::Ui| {
            crate::panels::widgets::form_row(ui, 90.0, t!("Name"), "", |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(ui.available_width()));
                enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.memory(|m| m.focused()).is_none() {
                    r.request_focus();
                }
            });
            let hint = if reserved(&name) {
                RichText::new(t!("Name is reserved for a preset")).color(theme.warn.c())
            } else if self.config.saved_workspaces.contains_key(name.trim()) {
                RichText::new(t!("Will be overwritten")).color(theme.warn.c())
            } else {
                RichText::new(t!("Saves the arrangement of all windows.")).color(theme.text_weak.c())
            };
            ui.label(hint.small());
        };
        let (answer, close) = prompt(ctx, "save-workspace", t!("Save workspace"), 420.0, theme, body, |ui| {
            let save = primary(ui, theme, valid, t!("Save"));
            (save, button(ui, t!("Cancel")))
        });
        let (save, cancel) = answer;
        if (save || enter) && self.save_dialog_valid(&name) {
            let name = name.trim().to_string();
            self.config.saved_workspaces.insert(name.clone(), self.layout.clone());
            self.config.active_workspace = name.clone();
            if self.persist() {
                tracing::info!(success = true, "{}", t!("Workspace \"{name}\" saved"));
            }
        } else if !cancel && !close {
            self.save_dialog = Some(name);
        }
    }

    fn save_dialog_valid(&self, name: &str) -> bool {
        !name.trim().is_empty() && Preset::by_name(name.trim()).is_none()
    }

    pub(super) fn show_controls(&mut self, ctx: &egui::Context) {
        if !self.show_controls_help {
            return;
        }
        let keys = &self.config.keybinds;
        let theme = &self.panels.theme;
        let config = &self.config;
        let height = (ctx.content_rect().height() - 120.0).max(200.0);
        self.show_controls_help = info_window(ctx, egui::Id::new("controls-help"), t!("Controls"), 540.0, false, theme, |ui| {
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                controls_group(ui, theme, "GIANTS", &[
                    (t!("Hold RMB + mouse").into(), t!("Look around")),
                    (format!("RMB + {}", keys.flight_keys()), t!("Forward/left/back/right/down/up")),
                    (format!("RMB + {}", keys.modifier(Gesture::Boost).label()), t!("3× faster")),
                    (t!("Mouse wheel").into(), t!("Move in view direction")),
                    (format!("{} / {}", keys.text(Command::Faster), keys.text(Command::Slower)), t!("Navigation speed")),
                ]);
                controls_group(ui, theme, t!("Blender"), &[
                    (t!("Drag MMB").into(), t!("Orbit")),
                    (t!("{} + drag MMB", keys.modifier(Gesture::Pan).label()), t!("Pan")),
                    (t!("Mouse wheel").into(), t!("Zoom")),
                ]);
                controls_group(ui, theme, t!("Gizmo"), &[
                    (crate::gizmo::GizmoMode::ALL.map(|mode| keys.text(mode.into())).join(" / "), t!("All / move / rotate / scale")),
                    (t!("Arrow, plane").into(), t!("Move along axis or in plane")),
                    (t!("Ring, white ring").into(), t!("Rotate around axis or view axis")),
                    (t!("Cube, center").into(), t!("Scale along axis or uniformly")),
                    (t!("{} while dragging", keys.modifier(Gesture::InvertSnap).label()), t!("Invert snapping")),
                    (t!("{} / RMB while dragging", keys.text(Command::GizmoCancel)), t!("Cancel")),
                ]);
                controls_group(ui, theme, t!("Splines"), &[
                    (keys.text(Command::SplineExtend), t!("Extend spline")),
                    (keys.text(Command::SplineExtrude), t!("Extrude spline point")),
                    ([Command::Delete, Command::SplineDeleteAlternate].map(|c| keys.text(c)).join(" / "), t!("Delete spline point")),
                ]);
                if config.blender_transforms {
                    let axes = if config.blender_z_up_keys {
                        t!("World axis (Y and Z swapped), again for object axis, then free")
                    } else {
                        t!("World axis, again for object axis, then free")
                    };
                    let axis_keys = [Command::AxisX, Command::AxisY, Command::AxisZ].map(|c| keys.text(c)).join(" / ");
                    controls_group(ui, theme, t!("Blender transformations"), &[
                        ([Command::StartMove, Command::StartRotate, Command::StartScale].map(|c| keys.text(c)).join(" / "), t!("Move / rotate / scale")),
                        (t!("Number").into(), t!("Meters, degrees or factor · Backspace corrects")),
                        (axis_keys.clone(), axes),
                        (t!("Shift + {axis_keys}"), t!("Plane when moving or scaling")),
                        (t!("{} / left click", keys.text(Command::ApplyTransform)), t!("Apply")),
                        (t!("{} / right click", keys.text(Command::GizmoCancel)), t!("Cancel")),
                    ]);
                }
            });
        });
    }

    pub(super) fn show_about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let theme = &self.panels.theme;
        self.show_about = info_window(ctx, egui::Id::new("about"), &t!("About {APP_NAME}"), 440.0, false, theme, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                if let Some(logo) = logo(ctx) {
                    ui.image((logo.id(), egui::Vec2::splat(LOGO)));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new(APP_NAME).size(theme.font_size + 9.0).strong().color(theme.text_strong.c()));
                    ui.label(RichText::new(t!("Version {}", env!("CARGO_PKG_VERSION").replace(".0-beta", " Beta"))).color(theme.accent_text()));
                    ui.label(t!("Editor for GIANTS I3D files: maps, vehicles, buildings and more (Farming Simulator 25)."));
                    ui.label(t!("Author: {}", "maxbtw0"));
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new("egui 0.35 · egui_dock 0.20 · wgpu 29 · Phosphor Icons").small().color(theme.text_weak.c()));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_is_averaged_without_dark_edges() {
        // Links deckendes Grün, rechts durchsichtig: Der Randpixel ist halb durchsichtiges Grün.
        let rgba = [[179, 224, 45, 255], [0, 0, 0, 0]].concat().repeat(2);
        let image = shrink(&egui::IconData { rgba, width: 2, height: 2 }, 1);
        let [r, g, _, a] = image.pixels[0].to_srgba_unmultiplied();
        assert_eq!(a, 127);
        assert!(r.abs_diff(179) < 3 && g.abs_diff(224) < 3, "{r} {g}");
    }
}
