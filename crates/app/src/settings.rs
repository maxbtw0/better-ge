//! Einstellungen mit separatem Entwurf bis zum Speichern.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;

use crate::camera::{NavScheme, SPEED_STEPS};
use crate::config::{AppConfig, GpuBackend, TEXTURE_SIZES};
use crate::keybinds::{Command, Keybinds, Modifier, GROUPS};

mod keyboard;
use keyboard::KeyboardPreview;

#[derive(Clone, PartialEq)]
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
    pub keybinds: Keybinds,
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
            keybinds: config.keybinds.clone(),
        }
    }
}

impl Settings {
    pub fn write_to(&self, config: &mut AppConfig) {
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
        config.keybinds.clone_from(&self.keybinds);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Navigation,
    Viewport,
    Graphics,
    Keybinds,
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
    recording: Option<Command>,
    keybind_error: Option<(Command, String)>,
    keybind_search: String,
    keyboard: KeyboardPreview,
    pub save_error: Option<String>,
}

impl SettingsWindow {
    pub fn new(config: &AppConfig) -> Self {
        let initial = Settings::from(config);
        Self {
            page: Page::Navigation,
            initial: initial.clone(),
            draft: initial,
            first_frame: true,
            next_position: None,
            recording: None,
            keybind_error: None,
            keybind_search: String::new(),
            keyboard: KeyboardPreview::default(),
            save_error: None,
        }
    }

    pub fn capture_key(&mut self, ctx: &egui::Context) {
        let Some(command) = self.recording else {
            return;
        };
        use egui::{Event, Key, KeyboardShortcut, Modifiers};
        let mut candidate = None;
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let shortcut = match event {
                    Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat: false,
                        ..
                    } if !matches!(
                        key,
                        Key::ControlLeft
                            | Key::ControlRight
                            | Key::ShiftLeft
                            | Key::ShiftRight
                            | Key::AltLeft
                            | Key::AltRight
                            | Key::SuperLeft
                            | Key::SuperRight
                    ) =>
                    {
                        Some(Ok(KeyboardShortcut::new(*modifiers, *key)))
                    }
                    Event::Copy if input.modifiers.matches_exact(Modifiers::COMMAND) => {
                        Some(Ok(Command::Copy.default_key()))
                    }
                    Event::Paste(_) if input.modifiers.matches_exact(Modifiers::COMMAND) => {
                        Some(Ok(Command::Paste.default_key()))
                    }
                    Event::Copy | Event::Cut | Event::Paste(_) => Some(Err(
                        "Diese Kombination ist für die Zwischenablage reserviert.".to_owned(),
                    )),
                    Event::Key { .. } | Event::Text(_) => None,
                    _ => return true,
                };
                if candidate.is_none() {
                    candidate = shortcut;
                }
                false
            });
        });
        if let Some(candidate) = candidate {
            let result = candidate.and_then(|shortcut| {
                if shortcut.logical_key == Key::Tab && shortcut.modifiers.is_none() {
                    return Err("Tab ist für die Tastaturnavigation reserviert.".into());
                }
                self.draft.keybinds.set_key(command, shortcut)
            });
            self.recording = None;
            self.keybind_error = result.err().map(|message| (command, message));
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
            let width_limit = if self.page == Page::Keybinds {
                if self.keyboard.visible {
                    1040.0
                } else {
                    530.0
                }
            } else {
                420.0
            };
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(0.0, width_limit));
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
            let previous_page = self.page;
            ui.horizontal_wrapped(|ui| {
                for (page, icon, label) in [
                    (Page::Navigation, icons::MOUSE, "Navigation"),
                    (Page::Viewport, icons::CUBE, "Viewport"),
                    (Page::Graphics, icons::MONITOR, "Grafik"),
                    (Page::Keybinds, icons::KEYBOARD, "Tastenkürzel"),
                ] {
                    let tab = ui.selectable_value(&mut self.page, page, format!("{icon} {label}"));
                    if first_frame && page == self.page {
                        tab.request_focus();
                    }
                }
            });
            if previous_page != self.page {
                self.recording = None;
                self.keybind_error = None;
            }
            ui.separator();
            if self.page == Page::Keybinds {
                self.keybind_toolbar(ui);
            }

            let height_limit = if self.page == Page::Keybinds {
                if self.keyboard.visible {
                    610.0
                } else {
                    430.0
                }
            } else {
                180.0
            };
            let content_height = (ctx.content_rect().height() - 160.0).clamp(0.0, height_limit);
            egui::ScrollArea::vertical()
                .id_salt(("settings-content", self.page as u8))
                .auto_shrink([false, false])
                .max_height(content_height)
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    match self.page {
                        Page::Navigation => self.navigation(ui),
                        Page::Viewport => self.viewport(ui),
                        Page::Graphics => self.graphics(ui),
                        Page::Keybinds => self.keybinds(ui),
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
                        return Some(Action::Save(self.draft.clone()));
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
        let keys = &self.draft.keybinds;
        let controls = match self.draft.nav_scheme {
            NavScheme::Giants => format!("Rechte Maustaste + {} zum Fliegen", keys.flight_keys()),
            NavScheme::Blender => format!(
                "Mittlere Maustaste zum Drehen, {} zum Verschieben",
                keys.modifier(crate::keybinds::Gesture::Pan).label()
            ),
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

    fn keybind_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.keybind_search)
                    .hint_text("Aktion oder Kürzel suchen …")
                    .desired_width(210.0)
                    .id_salt("keybind-search"),
            );
            if search.gained_focus() || search.changed() {
                self.recording = None;
            }
            if !self.keybind_search.is_empty() && ui.button("Leeren").clicked() {
                self.keybind_search.clear();
                search.request_focus();
            }
            if ui
                .toggle_value(&mut self.keyboard.visible, "Tastatur anzeigen")
                .changed()
            {
                self.recording = None;
            }
            if ui
                .add_enabled(
                    !self.draft.keybinds.is_default(),
                    egui::Button::new("Alle auf Standard zurücksetzen"),
                )
                .clicked()
            {
                self.draft.keybinds = Keybinds::default();
                self.recording = None;
                self.keybind_error = None;
            }
        });
    }

    fn keybinds(&mut self, ui: &mut egui::Ui) {
        if self.keyboard.visible {
            self.keyboard.show(ui, &self.draft.keybinds);
            ui.separator();
        }
        ui.label("Ein Kürzel anklicken und die neue Taste oder Kombination drücken.");
        let query = search_text(&self.keybind_search);
        let mut found = false;
        for &(heading, commands, gestures) in GROUPS {
            let keys = &self.draft.keybinds;
            let commands: Vec<_> = commands
                .iter()
                .copied()
                .filter(|command| {
                    let shortcut = keys.text(*command);
                    self.keyboard.matches_command(keys.key(*command))
                        && search_matches(&query, heading, command.label(), &shortcut)
                })
                .collect();
            let gestures: Vec<_> = gestures
                .iter()
                .copied()
                .filter(|gesture| {
                    let modifier = keys.modifier(*gesture);
                    self.keyboard.matches_gesture(modifier)
                        && search_matches(&query, heading, gesture.label(), modifier.label())
                })
                .collect();
            if commands.is_empty() && gestures.is_empty() {
                continue;
            }
            found = true;
            ui.add_space(12.0);
            ui.strong(heading);
            ui.separator();
            for command in commands {
                ui.push_id(command, |ui| {
                    ui.horizontal(|ui| {
                        let label = ui.label(command.label());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let recording = self.recording == Some(command);
                            let current = self.draft.keybinds.key(command);
                            let default = command.default_key();
                            if ui
                                .add_enabled(current != default, egui::Button::new("Standard"))
                                .on_hover_text("Dieses Kürzel zurücksetzen")
                                .clicked()
                            {
                                self.recording = None;
                                self.keybind_error = self
                                    .draft
                                    .keybinds
                                    .set_key(command, default)
                                    .err()
                                    .map(|message| (command, message));
                            }
                            let shortcut = if recording {
                                "Taste drücken …".into()
                            } else {
                                self.draft.keybinds.text(command)
                            };
                            let response = ui
                                .add_sized(
                                    [108.0, 24.0],
                                    egui::Button::new(shortcut).selected(recording),
                                )
                                .labelled_by(label.id)
                                .on_hover_text(if recording {
                                    "Klicken, um die Aufnahme abzubrechen"
                                } else {
                                    "Klicken, um das Kürzel zu ändern"
                                });
                            if response.clicked() {
                                self.recording = (!recording).then_some(command);
                                self.keybind_error = None;
                            }
                        });
                    });
                    if let Some((_, error)) = self
                        .keybind_error
                        .as_ref()
                        .filter(|(row, _)| *row == command)
                    {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                });
            }
            for gesture in gestures {
                ui.horizontal(|ui| {
                    let label = ui.label(gesture.label());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut modifier = self.draft.keybinds.modifier(gesture);
                        egui::ComboBox::from_id_salt(gesture)
                            .width(100.0)
                            .selected_text(modifier.label())
                            .show_ui(ui, |ui| {
                                for option in Modifier::ALL {
                                    ui.selectable_value(&mut modifier, option, option.label());
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        if modifier != self.draft.keybinds.modifier(gesture) {
                            self.draft.keybinds.set_modifier(gesture, modifier);
                        }
                    });
                });
            }
        }
        if !found {
            ui.label("Keine passenden Tastenkürzel gefunden.");
        }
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

fn search_text(text: &str) -> String {
    text.to_lowercase()
        .replace("steuerung", "strg")
        .replace("ctrl", "strg")
        .replace("shift", "umschalt")
        .replace(" +", "+")
        .replace("+ ", "+")
}

fn search_matches(query: &str, group: &str, action: &str, shortcut: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let text = search_text(&format!("{group} {action} {shortcut}"));
    query.split_whitespace().all(|term| text.contains(term))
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
        let output = ctx.run_ui(input, |_| {
            window.capture_key(ctx);
            action = window.show(ctx);
        });
        (output, action)
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .rev()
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
        click_at(ctx, window, pos)
    }

    fn click_at(
        ctx: &egui::Context,
        window: &mut SettingsWindow,
        pos: egui::Pos2,
    ) -> Option<Action> {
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

    #[test]
    fn keybind_tab_records_rejects_conflicts_and_saves() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Tastenkürzel").is_none());
        let press = |shortcut: egui::KeyboardShortcut| egui::Event::Key {
            key: shortcut.logical_key,
            modifiers: shortcut.modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        };

        assert!(click(&ctx, &mut window, &config.keybinds.text(Command::Open)).is_none());
        assert_eq!(window.recording, Some(Command::Open));
        let (output, action) = frame(&ctx, &mut window, vec![press(Command::Save.default_key())]);
        assert!(action.is_none());
        let error = format!(
            "{} ist bereits für „Speichern“ belegt.",
            config.keybinds.text(Command::Save)
        );
        let _ = text_position(&output, &error);
        assert_eq!(window.draft.keybinds, config.keybinds);

        assert!(click(&ctx, &mut window, &config.keybinds.text(Command::Open)).is_none());
        let control = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::ControlLeft);
        assert!(frame(&ctx, &mut window, vec![press(control)]).1.is_none());
        assert_eq!(window.recording, Some(Command::Open));
        let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F8);
        assert!(frame(&ctx, &mut window, vec![press(shortcut)]).1.is_none());
        assert_eq!(window.draft.keybinds.key(Command::Open), shortcut);
        assert_eq!(
            config.keybinds.key(Command::Open),
            Command::Open.default_key()
        );
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Speichern") else {
            panic!("Erwartet wurde der bestätigte Tastenkürzelentwurf");
        };
        settings.write_to(&mut config);
        assert_eq!(config.keybinds.key(Command::Open), shortcut);
    }

    #[test]
    fn search_matches_actions_and_key_combinations() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Tastenkürzel");
        click(&ctx, &mut window, "Aktion oder Kürzel suchen …");
        let (output, _) = frame(
            &ctx,
            &mut window,
            vec![egui::Event::Text("Ctrl + O".into())],
        );
        let _ = text_position(&output, "Öffnen");
        assert!(!output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Auswahl kopieren")
        }));
        assert!(search_matches(
            "speichern unter",
            "Datei",
            "Speichern unter",
            "Strg+Umschalt+S"
        ));
    }

    #[test]
    fn on_screen_control_filters_keys_and_a_click_shows_their_actions() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Tastenkürzel");
        click(&ctx, &mut window, "Tastatur anzeigen");
        assert!(window.keyboard.visible);
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let control = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Strg" => {
                    let center = text.visual_bounding_rect().center();
                    shape.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            })
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .expect("Strg-Taste");
        click_at(&ctx, &mut window, control);
        assert!(window
            .keyboard
            .matches_command(Command::SaveAs.default_key()));
        assert!(!window
            .keyboard
            .matches_command(Command::Focus.default_key()));
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let s = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "S" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("S-Taste");
        click_at(&ctx, &mut window, s);
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let _ = text_position(&output, "Speichern (Datei)");
        let _ = text_position(&output, "Speichern unter (Datei)");
        click(&ctx, &mut window, "English (US) · QWERTY");
        click(&ctx, &mut window, "F10");
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let _ = text_position(&output, "In dieser Ansicht frei");
    }
}
