//! Einstellungen mit separatem Entwurf bis zum Speichern.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;

use crate::camera::{NavScheme, SPEED_STEPS};
use crate::config::{AppConfig, GpuBackend, TEXTURE_SIZES};

#[derive(Clone, Copy, PartialEq)]
pub struct Settings {
    pub nav_scheme: NavScheme,
    pub nav_speed: f32,
    pub show_grid: bool,
    pub show_axes: bool,
    pub show_polycount: bool,
    pub use_view_distance: bool,
    pub gpu_backend: GpuBackend,
    pub vsync: bool,
    pub texture_max_size: u32,
    pub continuous_repaint: bool,
}

impl From<&AppConfig> for Settings {
    fn from(config: &AppConfig) -> Self {
        Self {
            nav_scheme: config.nav_scheme,
            nav_speed: config.nav_speed,
            show_grid: config.show_grid,
            show_axes: config.show_axes,
            show_polycount: config.show_polycount,
            use_view_distance: config.use_view_distance,
            gpu_backend: config.gpu_backend,
            vsync: config.vsync,
            texture_max_size: config.texture_max_size,
            continuous_repaint: config.continuous_repaint,
        }
    }
}

impl Settings {
    pub fn write_to(self, config: &mut AppConfig) {
        config.nav_scheme = self.nav_scheme;
        config.nav_speed = self.nav_speed;
        config.show_grid = self.show_grid;
        config.show_axes = self.show_axes;
        config.show_polycount = self.show_polycount;
        config.use_view_distance = self.use_view_distance;
        config.gpu_backend = self.gpu_backend;
        config.vsync = self.vsync;
        config.texture_max_size = self.texture_max_size;
        config.continuous_repaint = self.continuous_repaint;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Navigation,
    Viewport,
    Graphics,
}

pub enum Action {
    Save(Settings),
    Cancel,
}

pub struct SettingsWindow {
    page: Page,
    initial: Settings,
    draft: Settings,
    first_frame: bool,
    next_position: Option<egui::Pos2>,
    pub save_error: Option<String>,
}

impl SettingsWindow {
    pub fn new(config: &AppConfig) -> Self {
        let initial = Settings::from(config);
        Self {
            page: Page::Navigation,
            initial,
            draft: initial,
            first_frame: true,
            next_position: None,
            save_error: None,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Option<Action> {
        let first_frame = std::mem::take(&mut self.first_frame);
        let id = egui::Id::new("editor-settings");
        let mut area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .movable(false);
        if let Some(position) = self.next_position.take() {
            area = area.current_pos(position);
        }
        let modal = egui::Modal::new(id)
            .area(area)
            .frame(egui::Frame::window(&ctx.global_style()));
        let modal = modal.show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(0.0, 420.0));
            let heading = ui.heading("Einstellungen");
            let title_bar = egui::Rect::from_min_max(
                heading.rect.min,
                egui::pos2(ui.max_rect().right(), heading.rect.bottom() + 4.0),
            );
            let title = ui.interact(title_bar, id.with("title-bar"), egui::Sense::drag());
            let cursor = if title.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            let movement = title.on_hover_and_drag_cursor(cursor).drag_delta();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (page, icon, label) in [
                    (Page::Navigation, icons::MOUSE, "Navigation"),
                    (Page::Viewport, icons::CUBE, "Viewport"),
                    (Page::Graphics, icons::MONITOR, "Grafik"),
                ] {
                    let tab = ui.selectable_value(&mut self.page, page, format!("{icon} {label}"));
                    if first_frame && page == self.page {
                        tab.request_focus();
                    }
                }
            });
            ui.separator();

            let content_height = (ctx.content_rect().height() - 160.0).clamp(0.0, 180.0);
            egui::ScrollArea::vertical()
                .id_salt("settings-content")
                .auto_shrink([false, false])
                .max_height(content_height)
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    match self.page {
                        Page::Navigation => self.navigation(ui),
                        Page::Viewport => self.viewport(ui),
                        Page::Graphics => self.graphics(ui),
                    }
                });

            ui.separator();
            if let Some(error) = &self.save_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let action = ui
                .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let save = egui::Button::new("Speichern").fill(ui.visuals().selection.bg_fill);
                    if ui.add_enabled(self.draft != self.initial, save).clicked() {
                        return Some(Action::Save(self.draft));
                    }
                    ui.button("Abbrechen").clicked().then_some(Action::Cancel)
                })
                .inner;
            (action, movement)
        });

        if modal.should_close() {
            return Some(Action::Cancel);
        }
        let (action, movement) = modal.inner;
        if movement != egui::Vec2::ZERO {
            self.next_position = Some(modal.response.rect.center() + movement);
            ctx.request_repaint();
        }
        action
    }

    fn navigation(&mut self, ui: &mut egui::Ui) {
        let scheme_label = ui.strong("Kamerasteuerung");
        egui::ComboBox::from_id_salt("nav-scheme")
            .selected_text(self.draft.nav_scheme.label())
            .show_ui(ui, |ui| {
                for scheme in [NavScheme::Giants, NavScheme::Blender] {
                    ui.selectable_value(&mut self.draft.nav_scheme, scheme, scheme.label());
                }
            })
            .response
            .labelled_by(scheme_label.id);
        let controls = match self.draft.nav_scheme {
            NavScheme::Giants => "Rechte Maustaste + WASD/QE zum Fliegen",
            NavScheme::Blender => "Mittlere Maustaste zum Drehen, Umschalt zum Verschieben",
        };
        ui.label(RichText::new(controls).weak());
        ui.add_space(10.0);
        let speed_label = ui.strong("Navigationsgeschwindigkeit");
        egui::ComboBox::from_id_salt("nav-speed")
            .selected_text(format!("{} m/s", self.draft.nav_speed))
            .show_ui(ui, |ui| {
                for speed in SPEED_STEPS {
                    ui.selectable_value(&mut self.draft.nav_speed, speed, format!("{speed} m/s"));
                }
            })
            .response
            .labelled_by(speed_label.id);
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        ui.strong("Anzeige");
        ui.checkbox(&mut self.draft.show_grid, "Bodengitter");
        ui.checkbox(&mut self.draft.show_axes, "Achsen");
        ui.checkbox(&mut self.draft.show_polycount, "Renderstatistik einblenden");
        ui.checkbox(
            &mut self.draft.use_view_distance,
            "Sichtweite der Szene beachten (clipDistance)",
        );
    }

    fn graphics(&mut self, ui: &mut egui::Ui) {
        let backend_label = ui.strong("Grafik-Backend");
        egui::ComboBox::from_id_salt("gpu-backend")
            .selected_text(self.draft.gpu_backend.label())
            .show_ui(ui, |ui| {
                for backend in GpuBackend::ALL {
                    ui.selectable_value(&mut self.draft.gpu_backend, backend, backend.label());
                }
            })
            .response
            .labelled_by(backend_label.id);
        ui.checkbox(&mut self.draft.vsync, "VSync");
        ui.label(RichText::new("Backend und VSync greifen beim nächsten Start.").weak());
        ui.add_space(8.0);
        let texture_size_label = ui.strong("Maximale Texturgröße");
        egui::ComboBox::from_id_salt("texture-size")
            .selected_text(format!("{} px", self.draft.texture_max_size))
            .show_ui(ui, |ui| {
                for size in TEXTURE_SIZES {
                    ui.selectable_value(
                        &mut self.draft.texture_max_size,
                        size,
                        format!("{size} px"),
                    );
                }
            })
            .response
            .labelled_by(texture_size_label.id);
        ui.checkbox(
            &mut self.draft.continuous_repaint,
            "Kontinuierlich rendern (Benchmark)",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        ctx: &egui::Context,
        window: &mut SettingsWindow,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Action>) {
        let mut action = None;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 500.0),
            )),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |_| action = window.show(ctx));
        (output, action)
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().ends_with(label) => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect(label)
    }

    fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn click(ctx: &egui::Context, window: &mut SettingsWindow, label: &str) -> Option<Action> {
        frame(ctx, window, Vec::new());
        let (output, _) = frame(ctx, window, Vec::new());
        let pos = text_position(&output, label);
        frame(
            ctx,
            window,
            vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
        );
        frame(ctx, window, vec![pointer(pos, false)]).1
    }

    #[test]
    fn dialog_moves_with_its_title_bar() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        frame(&ctx, &mut window, Vec::new());
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let start = text_position(&output, "Einstellungen");
        let end = start + egui::vec2(80.0, 40.0);

        frame(
            &ctx,
            &mut window,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        let (_, action) = frame(&ctx, &mut window, vec![egui::Event::PointerMoved(end)]);
        assert!(action.is_none());
        frame(&ctx, &mut window, vec![pointer(end, false)]);
        let (output, _) = frame(&ctx, &mut window, Vec::new());

        let actual = text_position(&output, "Einstellungen");
        assert!(
            actual.distance(end) < 2.0,
            "Titelleiste bei {actual:?}, erwartet {end:?}"
        );
        assert!(matches!(
            click(&ctx, &mut window, "Abbrechen"),
            Some(Action::Cancel)
        ));
    }

    #[test]
    fn dialog_applies_only_the_saved_draft() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.active_workspace = "Fahrzeuglayout".into();
        config.theme.apply(&ctx);

        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Viewport").is_none());
        assert!(click(&ctx, &mut window, "Bodengitter").is_none());
        assert!(!window.draft.show_grid);
        assert!(matches!(
            click(&ctx, &mut window, "Abbrechen"),
            Some(Action::Cancel)
        ));
        assert!(config.show_grid);

        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Viewport").is_none());
        assert!(click(&ctx, &mut window, "Bodengitter").is_none());
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Speichern") else {
            panic!("Erwartet wurde der bestätigte Einstellungsentwurf");
        };
        settings.write_to(&mut config);
        assert!(!config.show_grid);
        assert_eq!(config.active_workspace, "Fahrzeuglayout");
    }
}
