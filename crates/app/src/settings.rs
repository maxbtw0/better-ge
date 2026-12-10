//! Einstellungen mit separatem Entwurf bis zum Speichern.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;

use crate::camera::{NavScheme, SPEED_STEPS};
use crate::config::{AppConfig, GpuBackend, TEXTURE_SIZES};
use crate::keybinds::{Command, Keybinds, Modifier, GROUPS};
use crate::toolbar::{ToolbarConfig, ToolbarItem};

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
    pub toolbar: ToolbarConfig,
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
            toolbar: config.toolbar.clone(),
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
        config.toolbar.clone_from(&self.toolbar);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Navigation,
    Viewport,
    Graphics,
    Toolbar,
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
    position: Option<egui::Pos2>,
    dialog_sizes: [Option<egui::Vec2>; 2],
    recording: Option<Command>,
    keybind_error: Option<(Command, String)>,
    keybind_search: String,
    keyboard: KeyboardPreview,
    keyboard_match: usize,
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
            position: None,
            dialog_sizes: [None, None],
            recording: None,
            keybind_error: None,
            keybind_search: String::new(),
            keyboard: KeyboardPreview::default(),
            keyboard_match: 0,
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
        let show_keyboard = self.page == Page::Keybinds && self.keyboard.visible;
        let size_slot = usize::from(show_keyboard);
        let custom_size = self.dialog_sizes[size_slot];
        let screen = ctx.content_rect();
        let max_size = (screen.size() - egui::vec2(36.0, 36.0)).max(egui::Vec2::splat(1.0));
        let min_size = egui::vec2(490.0, if show_keyboard { 405.0 } else { 205.0 }).min(max_size);
        let default_size = if show_keyboard {
            egui::vec2(980.0, 640.0)
        } else if matches!(self.page, Page::Keybinds | Page::Toolbar) {
            egui::vec2(640.0, 435.0)
        } else {
            egui::vec2(640.0, 280.0)
        };
        let size = custom_size
            .unwrap_or(default_size)
            .max(min_size)
            .min(max_size);
        let mut area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen.center())
            .movable(false);
        if let Some(position) = self.position {
            area = area.pivot(egui::Align2::LEFT_TOP).current_pos(position);
        }
        let modal = egui::Modal::new(id)
            .area(area)
            .frame(egui::Frame::window(&ctx.global_style()));
        let modal = modal.show(ctx, |ui| {
            ui.set_width(size.x);
            if show_keyboard {
                ui.set_min_height(size.y);
            }
            let top = ui.next_widget_position().y;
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
                    (Page::Toolbar, icons::TOOLBOX, "Werkzeugleiste"),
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
                ctx.request_repaint();
            }
            ui.separator();
            if self.page == Page::Keybinds {
                self.keybind_toolbar(ui);
            }

            let footer_height = ui.spacing().interact_size.y.max(24.0);
            let footer_space = footer_height
                + 2.0 * ui.spacing().item_spacing.y
                + 8.0
                + if self.save_error.is_some() { 30.0 } else { 0.0 };
            let content_bottom = top + size.y - footer_space;
            let (matches, jump, scroll_to_top) =
                if self.page == Page::Keybinds && show_keyboard && self.keyboard.visible {
                    let available = content_bottom - ui.next_widget_position().y;
                    // Unter der Tastatur bleiben Platz für den Status und mehrere Listeneinträge.
                    self.keyboard_section(ui, available - 146.0)
                } else {
                    (Vec::new(), None, false)
                };
            let content_height = (content_bottom - ui.next_widget_position().y).max(1.0);
            let mut list = egui::ScrollArea::vertical()
                .id_salt(("settings-content", self.page as u8))
                .auto_shrink([false, custom_size.is_none() && !show_keyboard])
                .animated(false)
                .max_height(content_height);
            if scroll_to_top {
                list = list.vertical_scroll_offset(0.0);
            }
            list.show(ui, |ui| {
                ui.add_space(8.0);
                match self.page {
                    Page::Navigation => self.navigation(ui),
                    Page::Viewport => self.viewport(ui),
                    Page::Graphics => self.graphics(ui),
                    Page::Toolbar => self.toolbar(ui),
                    Page::Keybinds => self.keybinds(ui, &matches, jump),
                }
            });

            ui.separator();
            if let Some(error) = &self.save_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let (action, resize) = ui
                .allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), footer_height),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let (_, rect) = ui.allocate_space(egui::vec2(22.0, footer_height));
                        let grip = ui.interact(rect, id.with("resize"), egui::Sense::drag());
                        let grip = grip
                            .on_hover_cursor(egui::CursorIcon::ResizeNwSe)
                            .on_hover_text("Ziehen, um die Fenstergröße zu ändern");
                        if grip.dragged() {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                        }
                        let corner = rect.right_bottom() - egui::vec2(3.0, 3.0);
                        let stroke = ui.style().interact(&grip).fg_stroke;
                        for length in [5.0, 9.0, 13.0] {
                            ui.painter().line_segment(
                                [
                                    corner - egui::vec2(length, 0.0),
                                    corner - egui::vec2(0.0, length),
                                ],
                                stroke,
                            );
                        }
                        let save =
                            egui::Button::new("Speichern").fill(ui.visuals().selection.bg_fill);
                        let save = ui.add_enabled(self.draft != self.initial, save).clicked();
                        let cancel = ui.button("Abbrechen").clicked();
                        let action = if save {
                            Some(Action::Save(self.draft.clone()))
                        } else {
                            cancel.then_some(Action::Cancel)
                        };
                        (action, grip.drag_delta())
                    },
                )
                .inner;
            (action, movement, resize, ui.min_size())
        });

        if modal.should_close() {
            return Some(Action::Cancel);
        }
        let (action, movement, resize, used_size) = modal.inner;
        if resize != egui::Vec2::ZERO {
            let previous = custom_size.map_or(used_size, |_| size);
            self.dialog_sizes[size_slot] = Some((previous + resize).max(min_size).min(max_size));
        }
        if movement != egui::Vec2::ZERO || resize != egui::Vec2::ZERO {
            self.position = Some(modal.response.rect.min + movement);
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
            if search.changed() {
                self.keyboard.clear_selection();
            }
            if !self.keybind_search.is_empty() && ui.button("Leeren").clicked() {
                self.keybind_search.clear();
                self.keyboard.clear_selection();
                search.request_focus();
            }
            if ui
                .toggle_value(&mut self.keyboard.visible, "Tastatur anzeigen")
                .changed()
            {
                self.recording = None;
                ui.ctx().request_repaint();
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

    fn keyboard_section(
        &mut self,
        ui: &mut egui::Ui,
        max_height: f32,
    ) -> (Vec<Command>, Option<Command>, bool) {
        ui.add_space(6.0);
        let changed = self.keyboard.show(ui, &self.draft.keybinds, max_height);
        let selection = self.keyboard.selected_key();
        let matches: Vec<_> = selection.map_or_else(Vec::new, |key| {
            GROUPS
                .iter()
                .flat_map(|(_, commands, _)| commands.iter().copied())
                .filter(|&command| {
                    let shortcut = self.draft.keybinds.key(command);
                    self.keyboard.matches_command(shortcut) && key.matches_command(shortcut)
                })
                .collect()
        });
        if changed || self.keyboard_match >= matches.len() {
            self.keyboard_match = 0;
        }
        if changed {
            self.recording = None;
        }
        ui.add_space(9.0);
        ui.separator();
        let next = ui
            .horizontal(|ui| {
                ui.set_min_height(ui.spacing().interact_size.y.max(24.0));
                let Some(key) = selection else {
                    ui.strong("Tastenbelegung");
                    return false;
                };
                ui.strong(format!("Taste {}", key.label));
                if matches.is_empty() {
                    ui.label(key.status());
                } else if matches.len() == 1 {
                    ui.label("1 Belegung");
                } else {
                    ui.label(format!("{} Belegungen", matches.len()));
                    return ui.button("Nächste Belegung").clicked();
                }
                false
            })
            .inner;
        if next {
            self.keyboard_match = (self.keyboard_match + 1) % matches.len();
        }
        let jump = if changed || next {
            matches.get(self.keyboard_match).copied()
        } else {
            None
        };
        (matches, jump, changed && selection.is_none())
    }

    fn keybinds(&mut self, ui: &mut egui::Ui, matches: &[Command], jump: Option<Command>) {
        if !self.keyboard.visible {
            ui.label("Ein Kürzel anklicken und die neue Taste oder Kombination drücken.");
        }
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
                        && (matches.contains(command)
                            || search_matches(&query, heading, command.label(), &shortcut))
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
                let frame = if matches.contains(&command) {
                    let active = matches.get(self.keyboard_match) == Some(&command);
                    egui::Frame::new()
                        .fill(ui.visuals().selection.bg_fill.gamma_multiply(if active {
                            0.58
                        } else {
                            0.28
                        }))
                        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
                } else {
                    egui::Frame::new()
                };
                let row = ui.push_id(command, |ui| {
                    frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let label = ui.label(command.label());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let recording = self.recording == Some(command);
                                    let current = self.draft.keybinds.key(command);
                                    let default = command.default_key();
                                    if ui
                                        .add_enabled(
                                            current != default,
                                            egui::Button::new("Standard"),
                                        )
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
                                },
                            );
                        });
                        if let Some((_, error)) = self
                            .keybind_error
                            .as_ref()
                            .filter(|(row, _)| *row == command)
                        {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                    });
                });
                if jump == Some(command) {
                    row.response.scroll_to_me(Some(egui::Align::Center));
                }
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

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let tb = &mut self.draft.toolbar;
        ui.checkbox(&mut tb.visible, "Werkzeugleiste anzeigen");
        ui.label(RichText::new("Links die Leiste in ihrer Reihenfolge, rechts die noch freien Einträge. Nicht mögliche Aktionen werden in der Leiste ausgegraut.").weak());
        ui.add_space(6.0);
        let row = |ui: &mut egui::Ui, item: ToolbarItem| {
            if item == ToolbarItem::Separator {
                ui.label(RichText::new("──── Trenner").weak());
            } else {
                ui.label(format!("{}  {}", item.icon(), item.label()));
            }
        };
        let (mut shift, mut remove, mut add) = (None, None, None);
        ui.columns(2, |cols| {
            cols[0].strong("In der Leiste");
            let count = tb.items.len();
            for (i, &item) in tb.items.iter().enumerate() {
                cols[0].push_id(("toolbar-item", i), |ui| {
                    ui.horizontal(|ui| {
                        if ui.small_button(icons::X).on_hover_text("Entfernen").clicked() {
                            remove = Some(i);
                        }
                        if ui.add_enabled(i > 0, egui::Button::new(icons::ARROW_UP).small()).on_hover_text("Nach links").clicked() {
                            shift = Some((i, -1));
                        }
                        if ui.add_enabled(i + 1 < count, egui::Button::new(icons::ARROW_DOWN).small()).on_hover_text("Nach rechts").clicked() {
                            shift = Some((i, 1));
                        }
                        row(ui, item);
                    });
                });
            }
            if count == 0 {
                cols[0].label(RichText::new("(leer)").weak());
            }
            cols[1].strong("Verfügbar");
            for item in tb.available() {
                cols[1].horizontal(|ui| {
                    if ui.small_button(icons::PLUS).on_hover_text("Am Ende anfügen").clicked() {
                        add = Some(item);
                    }
                    row(ui, item);
                });
            }
            cols[1].add_space(10.0);
            if cols[1].add_enabled(*tb != ToolbarConfig::default(), egui::Button::new(format!("{} Standard wiederherstellen", icons::ARROW_COUNTER_CLOCKWISE))).clicked() {
                *tb = ToolbarConfig::default();
            }
        });
        if let Some(i) = remove {
            tb.remove(i);
        }
        if let Some((i, d)) = shift {
            tb.shift(i, d);
        }
        if let Some(item) = add {
            tb.add(item);
        }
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

    fn visible_text(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                let center = text.visual_bounding_rect().center();
                shape.clip_rect.contains(center).then_some(center)
            }
            _ => None,
        })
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
        let end = start + egui::vec2(52.0, 40.0);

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
    fn dialog_resizes_from_the_bottom_right() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        let id = egui::Id::new("editor-settings").with("resize");
        for _ in 0..4 {
            frame(&ctx, &mut window, Vec::new());
        }
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let title = text_position(&output, "Einstellungen");
        let start = ctx.read_response(id).unwrap().rect.center();
        let end = start + egui::vec2(46.0, 60.0);
        frame(
            &ctx,
            &mut window,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        frame(&ctx, &mut window, vec![egui::Event::PointerMoved(end)]);
        frame(&ctx, &mut window, vec![pointer(end, false)]);
        let (output, _) = frame(&ctx, &mut window, Vec::new());

        assert!(window.dialog_sizes[0].is_some());
        assert!(text_position(&output, "Einstellungen").distance(title) < 2.0);
        let grip = ctx.read_response(id).unwrap().rect.center();
        assert!(
            grip.x > start.x + 30.0 && grip.y > start.y + 35.0,
            "{grip:?}"
        );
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
    fn toolbar_tab_customizes_the_draft_and_saves_it() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Werkzeugleiste").is_none());
        assert!(click(&ctx, &mut window, "Werkzeugleiste anzeigen").is_none());
        assert!(!window.draft.toolbar.visible);
        window.draft.toolbar.remove(0);
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Speichern") else {
            panic!("Entwurf wird gespeichert");
        };
        settings.write_to(&mut config);
        assert!(!config.toolbar.visible);
        assert_eq!(config.toolbar.available(), [ToolbarItem::Separator, ToolbarItem::New]);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Werkzeugleiste").is_none());
        assert!(click(&ctx, &mut window, &format!("{} Standard wiederherstellen", icons::ARROW_COUNTER_CLOCKWISE)).is_none());
        assert_eq!(window.draft.toolbar.items, ToolbarConfig::default().items);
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
    fn hiding_the_keyboard_leaves_a_compact_footer_under_short_results() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Tastenkürzel");
        click(&ctx, &mut window, "Tastatur anzeigen");
        assert!(window.keyboard.visible);
        click(&ctx, &mut window, "Tastatur anzeigen");
        assert!(!window.keyboard.visible);
        window.keybind_search = "Ctrl+O".into();

        frame(&ctx, &mut window, Vec::new());
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let row = text_position(&output, "Öffnen");
        let footer = text_position(&output, "Abbrechen");
        let gap = footer.y - row.y;
        assert!(
            (10.0..70.0).contains(&gap),
            "Abstand bis zur Fußleiste: {gap}"
        );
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
        assert!(visible_text(&output, "Speichern unter").is_some());
        assert!(visible_text(&output, "Nächste Belegung").is_some());
        click(&ctx, &mut window, "English (US) · QWERTY");
        click(&ctx, &mut window, "F10");
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let _ = text_position(&output, "In dieser Ansicht frei");
    }

    #[test]
    fn keyboard_stays_in_place_while_jumping_between_distant_bindings() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Tastenkürzel");
        click(&ctx, &mut window, "Tastatur anzeigen");
        frame(&ctx, &mut window, Vec::new());
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let escape = visible_text(&output, "Esc").expect("Esc-Taste");
        assert!(visible_text(&output, "Transformation abbrechen").is_none());
        click_at(&ctx, &mut window, escape);
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        assert_eq!(visible_text(&output, "Esc"), Some(escape));
        assert!(visible_text(&output, "Transformation abbrechen").is_some());
        assert!(visible_text(&output, "Nächste Belegung").is_some());

        click(&ctx, &mut window, "Nächste Belegung");
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        assert_eq!(visible_text(&output, "Esc"), Some(escape));
        assert!(visible_text(&output, "Zeichnen abbrechen").is_some());
    }
}
