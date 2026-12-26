//! Einstellungen mit separatem Entwurf bis zum Speichern. Die Darstellung wird als Live-Vorschau
//! angewendet (siehe SettingsWindow::preview_theme) und beim Abbrechen zurückgenommen.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;

use crate::camera::{NavScheme, SPEED_STEPS};
use crate::config::{AppConfig, GpuBackend, SelectionDisplay, DEFAULT_SELECTION_COLOR, TEXTURE_BUDGET, TEXTURE_SIZES};
use crate::keybinds::{Command, Keybinds, Modifier, GROUPS};
use crate::stats_overlay::{self, StatsConfig};
use crate::theme::{Appearance, Rgb, Theme, ThemeKind, ViewportBackground, ACCENTS, FONT_SIZES};
use crate::gizmo::{GizmoMode, GizmoSettings, GizmoSpace};
use crate::toolbar::{ToolbarConfig, ToolbarItem};
use crate::toolbar_icons::{self, Icon, IconCache, ScriptEntry, FILE, SYMBOL, SYMBOLS};
use crate::view_options::{ProfileValues, QualityProfile};

mod keyboard;
mod scripts;
mod widgets;
use keyboard::KeyboardPreview;
use widgets::{card, hint, row, toggle_row};

/// Alle Felder des Entwurfs; jedes gibt es unter demselben Namen in [`AppConfig`].
macro_rules! settings {
    ($($(#[$meta:meta])* pub $field:ident: $ty:ty,)*) => {
        #[derive(Clone, PartialEq)]
        pub struct Settings {
            $($(#[$meta])* pub $field: $ty,)*
        }

        impl From<&AppConfig> for Settings {
            fn from(config: &AppConfig) -> Self {
                Self { $($field: config.$field.clone(),)* }.checked()
            }
        }

        impl Settings {
            pub fn write_to(&self, config: &mut AppConfig) {
                let checked = self.clone().checked();
                $(config.$field = checked.$field;)*
                config.fs22_dir = normalize_game_dir(&config.fs22_dir);
            }
        }
    };
}

settings! {
    pub language: i18n::Language,
    pub appearance: Appearance,
    pub nav_scheme: NavScheme,
    pub nav_speed: f32,
    pub blender_transforms: bool,
    pub blender_z_up_keys: bool,
    pub transform_guides: bool,
    pub show_grid: bool,
    pub show_axes: bool,
    pub selection_display: SelectionDisplay,
    pub selection_color: Rgb,
    pub show_polycount: bool,
    pub stats_overlay: StatsConfig,
    pub use_view_distance: bool,
    pub gpu_backend: GpuBackend,
    pub vsync: bool,
    pub texture_max_size: u32,
    pub undo_steps: usize,
    pub continuous_repaint: bool,
    pub keybinds: Keybinds,
    pub toolbar: ToolbarConfig,
    pub game_dir: PathBuf,
    pub fs22_dir: PathBuf,
    pub blender_path: Option<PathBuf>,
    pub test_runner: Option<PathBuf>,
    pub giants_editor: Option<PathBuf>,
    pub show_terrain: bool,
    pub hide_decal_meshes: bool,
    pub textures: bool,
    pub normal_maps: bool,
    pub normal_map_directx: bool,
    pub terrain_textures: bool,
    pub terrain_fallback_layer: String,
    pub ground_detail: bool,
    pub ground_parallax: f32,
    pub plow_share: bool,
    pub show_foliage: bool,
    pub foliage_distance: f32,
    pub weather: [f32; 4],
    pub shadows: bool,
    pub shadow_resolution: u32,
    pub shadow_distance: f32,
    pub shadow_foliage: bool,
    pub soft_shadows: bool,
    pub ge_lighting: bool,
    pub terrain_detail: f32,
    pub quality_profile: QualityProfile,
    pub texture_streaming: bool,
    pub texture_budget_mb: u32,
    pub gizmo: GizmoSettings,
    pub script_protection: bool,
    pub script_folders: Vec<PathBuf>,
    pub mcp: bool,
}

impl Settings {
    fn checked(mut self) -> Self {
        self.undo_steps = self.undo_steps.clamp(1, 256);
        self.stats_overlay = self.stats_overlay.checked();
        self.texture_budget_mb = self.texture_budget_mb.clamp(*TEXTURE_BUDGET.start(), *TEXTURE_BUDGET.end());
        self
    }

    fn profile_values(&self) -> ProfileValues {
        ProfileValues {
            shadows: self.shadows,
            shadow_resolution: self.shadow_resolution,
            shadow_distance: self.shadow_distance,
            soft_shadows: self.soft_shadows,
            foliage_distance: self.foliage_distance,
            terrain_detail: self.terrain_detail,
            texture_max_size: self.texture_max_size,
        }
    }

    /// Gewähltes Profil, solange seine Werte gelten; sonst benutzerdefiniert.
    fn active_profile(&self) -> QualityProfile {
        let p = self.quality_profile;
        if p.values() == Some(self.profile_values()) { p } else { QualityProfile::Custom }
    }

    fn apply_profile(&mut self, p: QualityProfile) {
        self.quality_profile = p;
        let Some(v) = p.values() else { return };
        self.shadows = v.shadows;
        self.shadow_resolution = v.shadow_resolution;
        self.shadow_distance = v.shadow_distance;
        self.soft_shadows = v.soft_shadows;
        self.foliage_distance = v.foliage_distance;
        self.terrain_detail = v.terrain_detail;
        self.texture_max_size = v.texture_max_size;
    }
}

/// Vorgaben für die Auswahlfarbe (Name, Farbe); daneben ist jede eigene Farbe möglich.
const SELECTION_COLORS: [(&str, Rgb); 6] = [
    (i18n::tn!("Yellow-orange (default)"), DEFAULT_SELECTION_COLOR),
    (i18n::tn!("Yellow"), Rgb(255, 225, 0)),
    (i18n::tn!("Green (like GIANTS Editor)"), Rgb(60, 255, 40)),
    (i18n::tn!("Turquoise"), Rgb(0, 220, 255)),
    (i18n::tn!("Pink"), Rgb(255, 60, 200)),
    (i18n::tn!("White"), Rgb(255, 255, 255)),
];

/// Vorgaben für die Textfarbe der Statistik.
const STATS_COLORS: [(&str, Rgb); 6] = [
    (i18n::tn!("White (default)"), stats_overlay::DEFAULT_COLOR),
    (i18n::tn!("Yellow"), Rgb(255, 225, 0)),
    (i18n::tn!("Green"), Rgb(60, 255, 40)),
    (i18n::tn!("Turquoise"), Rgb(0, 220, 255)),
    (i18n::tn!("Pink"), Rgb(255, 60, 200)),
    (i18n::tn!("Black"), Rgb(0, 0, 0)),
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Appearance,
    Navigation,
    Viewport,
    Scene,
    Graphics,
    Paths,
    Scripts,
    Toolbar,
    Keybinds,
}

impl Page {
    const ALL: [Page; 9] = [Page::Appearance, Page::Navigation, Page::Viewport, Page::Scene, Page::Graphics, Page::Paths, Page::Scripts, Page::Toolbar, Page::Keybinds];

    fn icon(self) -> &'static str {
        match self {
            Page::Appearance => icons::PALETTE,
            Page::Navigation => icons::MOUSE,
            Page::Viewport => icons::CUBE,
            Page::Scene => icons::MOUNTAINS,
            Page::Graphics => icons::MONITOR,
            Page::Paths => icons::FOLDER_OPEN,
            Page::Scripts => icons::CODE,
            Page::Toolbar => icons::TOOLBOX,
            Page::Keybinds => icons::KEYBOARD,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Page::Appearance => t!("Appearance"),
            Page::Navigation => t!("Navigation"),
            Page::Viewport => t!("Viewport"),
            Page::Scene => t!("Scene##page"),
            Page::Graphics => t!("Graphics"),
            Page::Paths => t!("Paths"),
            Page::Scripts => t!("Scripts & MCP"),
            Page::Toolbar => t!("Toolbar"),
            Page::Keybinds => t!("Keyboard shortcuts"),
        }
    }

    fn description(self) -> &'static str {
        match self {
            Page::Appearance => t!("Language, theme, accent color and font size. Changes are visible immediately as a preview."),
            Page::Navigation => t!("Camera and object controls in the 3D window."),
            Page::Viewport => t!("Additional overlays in the 3D window."),
            Page::Scene => t!("Materials, terrain, field ground, foliage and the preview of the placeable shaders."),
            Page::Graphics => t!("Renderer, quality profile, shadows, textures and redrawing."),
            Page::Paths => t!("Where the base game is installed. `$data` and the shader folder follow from it."),
            Page::Scripts => t!("What Python scripts may do, and access for AI programs."),
            Page::Toolbar => t!("Content, order and icons of the bar below the menu. Scripts can be pinned as buttons."),
            Page::Keybinds => t!("Click a shortcut and press the new key or combination."),
        }
    }
}

pub enum Action {
    Save(Settings),
    Cancel,
    /// Texturen und Shader sofort neu laden (Dialog bleibt offen).
    ReloadTextures,
}

/// Standardgröße des Dialogs; wird auf den Bildschirm begrenzt und bleibt für alle Seiten gleich.
const DEFAULT_SIZE: egui::Vec2 = egui::vec2(1040.0, 720.0);
const MIN_SIZE: egui::Vec2 = egui::vec2(640.0, 420.0);

pub struct SettingsWindow {
    page: Page,
    initial: Settings,
    draft: Settings,
    first_frame: bool,
    position: Option<egui::Pos2>,
    dialog_size: Option<egui::Vec2>,
    recording: Option<Command>,
    keybind_error: Option<(Command, String)>,
    keybind_search: String,
    keyboard: KeyboardPreview,
    keyboard_match: usize,
    pub save_error: Option<String>,
    /// Terrain-Layer der offenen Map (für „Standard-Layer ohne Gewicht“) und der automatisch gewählte.
    pub terrain_layers: Vec<String>,
    pub auto_layer: Option<String>,
    /// Skripte, die sich an die Werkzeugleiste heften lassen.
    pub scripts: Vec<ScriptEntry>,
    icons: IconCache,
    /// Vom Inhalt ausgelöste Aktion (z. B. Neu laden).
    pending: Option<Action>,
    /// Rückfrage vor dem Einschalten von etwas Riskantem.
    risk: Option<scripts::Risk>,
}

impl SettingsWindow {
    pub fn new(config: &AppConfig) -> Self {
        let initial = Settings::from(config);
        Self {
            page: Page::Appearance,
            initial: initial.clone(),
            draft: initial,
            first_frame: true,
            position: None,
            dialog_size: None,
            recording: None,
            keybind_error: None,
            keybind_search: String::new(),
            keyboard: KeyboardPreview::default(),
            keyboard_match: 0,
            save_error: None,
            terrain_layers: Vec::new(),
            auto_layer: None,
            scripts: Vec::new(),
            icons: IconCache::default(),
            pending: None,
            risk: None,
        }
    }

    /// Theme des Entwurfs; die App zeigt es als Vorschau, solange der Dialog offen ist.
    pub fn preview_theme(&self) -> Theme {
        self.draft.appearance.theme()
    }

    pub fn preview_language(&self) -> i18n::Language {
        self.draft.language
    }

    /// Entwurf der Darstellung (Live-Vorschau, solange der Dialog offen ist).
    pub fn preview_appearance(&self) -> &Appearance {
        &self.draft.appearance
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
                        t!("This combination is reserved for the clipboard.").to_owned(),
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
                    return Err(t!("Tab is reserved for keyboard navigation.").into());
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
        let theme = self.preview_theme();
        let screen = ctx.content_rect();
        let max_size = (screen.size() - egui::vec2(36.0, 36.0)).max(egui::Vec2::splat(1.0));
        let min_size = MIN_SIZE.min(max_size);
        let size = self.dialog_size.unwrap_or(DEFAULT_SIZE).max(min_size).min(max_size);
        crate::window_drag::drag_window(ctx, id.with("title-bar"), id, size, &mut self.position);
        let mut area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen.center())
            .movable(false);
        if let Some(position) = self.position {
            area = area.pivot(egui::Align2::LEFT_TOP).current_pos(position);
        }
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::ZERO).fill(theme.bg_panel.c());
        let modal = egui::Modal::new(id).area(area).frame(frame);
        let modal = modal.show(ctx, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(size.x);
            ui.set_min_height(size.y);
            let top = ui.next_widget_position().y;

            // Titelleiste (zum Verschieben ziehen)
            let close = self.title_bar(ui, id, &theme);
            let line_y = ui.next_widget_position().y;
            ui.painter().hline(ui.max_rect().x_range(), line_y, egui::Stroke::new(1.0, theme.border.c()));
            ui.add_space(1.0);

            // Seitenleiste | Inhalt
            let footer_row = ui.spacing().interact_size.y.max(26.0);
            let footer_height = footer_row + 2.0 * FOOTER_PADDING + 1.0;
            let body_top = ui.next_widget_position().y;
            let body_height = (top + size.y - footer_height - body_top).max(40.0);
            let (body, _) = ui.allocate_exact_size(egui::vec2(size.x, body_height), egui::Sense::hover());
            let sidebar_width = if size.x < 820.0 { 176.0 } else { 212.0 };
            let sidebar = egui::Rect::from_min_size(body.min, egui::vec2(sidebar_width, body_height));
            ui.painter().rect_filled(sidebar, 0.0, theme.bg_tabbar.c());
            ui.painter().vline(sidebar.right(), sidebar.y_range(), egui::Stroke::new(1.0, theme.border.c()));
            let previous_page = self.page;
            let mut side = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("settings-sidebar")
                    .max_rect(sidebar.shrink2(egui::vec2(10.0, 12.0)))
                    .layout(egui::Layout::top_down_justified(egui::Align::Min)),
            );
            self.sidebar(&mut side, &theme, first_frame);
            if previous_page != self.page {
                self.recording = None;
                self.keybind_error = None;
                ctx.request_repaint();
            }
            let content = egui::Rect::from_min_max(egui::pos2(sidebar.right() + 1.0, body.top()), body.max).shrink2(egui::vec2(24.0, 0.0));
            let mut inner = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("settings-content", self.page as u8))
                    .max_rect(content)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            inner.spacing_mut().item_spacing.y = 4.0;
            self.content(&mut inner, &theme, content.bottom());

            // Fußleiste
            let line_y = ui.next_widget_position().y;
            ui.painter().hline(ui.max_rect().x_range(), line_y, egui::Stroke::new(1.0, theme.border.c()));
            ui.add_space(1.0 + FOOTER_PADDING);
            let (action, resize) = self.footer(ui, id, &theme, footer_row);
            ui.add_space(FOOTER_PADDING);
            let action = action.or(close.then_some(Action::Cancel));
            (action, resize)
        });

        if self.risk.is_some() {
            self.show_risk(ctx, &theme);
            return None;
        }
        if modal.should_close() {
            return Some(Action::Cancel);
        }
        let (action, resize) = modal.inner;
        if resize != egui::Vec2::ZERO {
            let previous = self.dialog_size.unwrap_or(size).max(min_size).min(max_size);
            self.dialog_size = Some((previous + resize).max(min_size).min(max_size));
        }
        if resize != egui::Vec2::ZERO {
            // linke obere Ecke festhalten, auch wenn das Fenster bisher zentriert war
            self.position = Some(modal.response.rect.min);
            ctx.request_repaint();
        }
        action.or_else(|| self.pending.take())
    }

    fn title_bar(&mut self, ui: &mut egui::Ui, id: egui::Id, theme: &Theme) -> bool {
        let fs = theme.font_size;
        let header = egui::Frame::new().inner_margin(egui::Margin { left: 20, right: 12, top: 12, bottom: 12 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::GEAR_SIX).size(fs + 9.0).color(theme.accent_text()));
                ui.add_space(2.0);
                ui.label(RichText::new(t!("Settings")).size(fs + 7.0).strong().color(theme.text_strong.c()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Button::new(RichText::new(icons::X).size(fs + 3.0)).frame_when_inactive(false).min_size(egui::vec2(30.0, 30.0)))
                        .on_hover_text(t!("Close without saving (Esc)"))
                })
                .inner
            })
            .inner
        });
        let close = header.inner;
        let mut drag_rect = header.response.rect;
        drag_rect.max.x = close.rect.left() - 4.0;
        let title = ui.interact(drag_rect, id.with("title-bar"), egui::Sense::drag());
        let cursor = if title.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab };
        title.on_hover_and_drag_cursor(cursor);
        close.clicked()
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, theme: &Theme, first_frame: bool) {
        ui.spacing_mut().item_spacing.y = 3.0;
        for page in Page::ALL {
            let selected = self.page == page;
            let item = widgets::nav_item(ui, theme, selected, page.icon(), page.label());
            if first_frame && selected {
                item.request_focus();
            }
            if item.clicked() {
                self.page = page;
            }
        }
    }

    fn content(&mut self, ui: &mut egui::Ui, theme: &Theme, bottom: f32) {
        ui.add_space(18.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(self.page.label()).size(theme.font_size + 7.0).strong().color(theme.text_strong.c()));
        });
        ui.label(RichText::new(self.page.description()).color(theme.text_weak.c()));
        ui.add_space(12.0);
        if self.page == Page::Keybinds {
            self.keybind_toolbar(ui, theme);
            ui.add_space(6.0);
        }
        let (matches, jump, scroll_to_top) = if self.page == Page::Keybinds && self.keyboard.visible {
            let available = bottom - ui.next_widget_position().y;
            // Unter der Tastatur bleiben Platz für den Status und mehrere Listeneinträge.
            self.keyboard_section(ui, theme, available - 150.0)
        } else {
            (Vec::new(), None, false)
        };
        let height = (bottom - ui.next_widget_position().y).max(1.0);
        let mut list = egui::ScrollArea::vertical()
            .id_salt(("settings-scroll", self.page as u8))
            .auto_shrink([false, false])
            .animated(false)
            .max_height(height);
        if scroll_to_top {
            list = list.vertical_scroll_offset(0.0);
        }
        list.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_width(ui.available_width() - 6.0);
            match self.page {
                Page::Appearance => self.appearance(ui, theme),
                Page::Navigation => self.navigation(ui, theme),
                Page::Viewport => self.viewport(ui, theme),
                Page::Scene => self.scene(ui, theme),
                Page::Graphics => self.graphics(ui, theme),
                Page::Paths => self.paths(ui, theme),
                Page::Scripts => self.scripts_page(ui, theme),
                Page::Toolbar => self.toolbar(ui, theme),
                Page::Keybinds => self.keybinds(ui, theme, &matches, jump),
            }
            ui.add_space(14.0);
        });
    }

    fn footer(&mut self, ui: &mut egui::Ui, id: egui::Id, theme: &Theme, height: f32) -> (Option<Action>, egui::Vec2) {
        let changed = self.draft != self.initial;
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width() - 6.0, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(error) = &self.save_error {
                    ui.label(RichText::new(format!("{} {error}", icons::WARNING_CIRCLE)).color(theme.error.c()));
                } else if changed {
                    ui.label(RichText::new(icons::CIRCLE).size(9.0).color(theme.accent_text()));
                    ui.label(RichText::new(t!("Unsaved changes")).color(theme.text.c()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (_, rect) = ui.allocate_space(egui::vec2(18.0, height));
                    let grip = ui.interact(rect, id.with("resize"), egui::Sense::drag());
                    let grip = grip.on_hover_cursor(egui::CursorIcon::ResizeNwSe).on_hover_text(t!("Drag to resize the window"));
                    if grip.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                    }
                    let corner = rect.right_bottom() + egui::vec2(2.0, 2.0);
                    let stroke = egui::Stroke::new(1.0, if grip.hovered() || grip.dragged() { theme.text.c() } else { theme.text_weak.c() });
                    for length in [5.0, 9.0, 13.0] {
                        ui.painter().line_segment([corner - egui::vec2(length, 0.0), corner - egui::vec2(0.0, length)], stroke);
                    }
                    ui.add_space(6.0);
                    let button_size = egui::vec2(110.0, height);
                    let save = ui.add_enabled(changed, theme.primary_button(t!("Save")).min_size(button_size)).clicked();
                    let cancel = ui.add(egui::Button::new(t!("Cancel")).min_size(button_size)).clicked();
                    let action = if save {
                        Some(Action::Save(self.draft.clone()))
                    } else {
                        cancel.then_some(Action::Cancel)
                    };
                    (action, grip.drag_delta())
                })
                .inner
            })
            .inner
        })
        .inner
    }

    // ------------------------------------------------------------------ Seiten

    fn appearance(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let language = &mut self.draft.language;
        card(ui, theme, t!("Language"), |ui| {
            widgets::segmented_row(ui, theme, t!("Language"), t!("Applies to the whole interface. Python scripts and the log stay in English."), language, &i18n::Language::ALL.map(|l| (l, l.name())));
        });
        let a = &mut self.draft.appearance;
        card(ui, theme, t!("Theme"), |ui| {
            let gap = 12.0;
            let count = ThemeKind::ALL.len() as f32;
            let width = ((ui.available_width() - (count - 1.0) * gap) / count).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for kind in ThemeKind::ALL {
                    if widgets::theme_tile(ui, theme, Theme::new(kind, a.accent, theme.font_size), a.theme == kind, width).clicked() {
                        a.theme = kind;
                    }
                }
            });
        });
        card(ui, theme, t!("Accent color"), |ui| {
            ui.label(RichText::new(t!("Marks the selection, active elements and the main action of each dialog.")).color(theme.text_weak.c()));
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                for (name, color) in ACCENTS {
                    if widgets::swatch(ui, theme, color, a.accent == color).on_hover_text(i18n::tr(name)).clicked() {
                        a.accent = color;
                    }
                }
                ui.add_space(8.0);
                let mut rgb = [a.accent.0, a.accent.1, a.accent.2];
                if ui.color_edit_button_srgb(&mut rgb).on_hover_text(t!("Choose own color")).changed() {
                    a.accent = Rgb(rgb[0], rgb[1], rgb[2]);
                }
                let name = ACCENTS.iter().find(|(_, c)| *c == a.accent).map_or_else(|| t!("Custom · #{:02X}{:02X}{:02X}", a.accent.0, a.accent.1, a.accent.2), |(n, _)| i18n::tr(n).to_owned());
                ui.label(RichText::new(name).color(theme.text.c()));
            });
        });
        card(ui, theme, t!("Font"), |ui| {
            row(ui, theme, t!("Font size"), t!("Applies to the whole interface."), |ui| {
                ui.add(egui::Slider::new(&mut a.font_size, FONT_SIZES).step_by(0.5).suffix(" pt"))
            });
        });
        card(ui, theme, t!("3D window"), |ui| {
            widgets::segmented_row(ui, theme, t!("Background"), t!("Gray behind scenes without a sky. “By theme” is dark for dark themes and light for the light theme."), &mut a.viewport_background, &[
                (ViewportBackground::Auto, t!("By theme")),
                (ViewportBackground::Dark, t!("Dark (Blender)")),
                (ViewportBackground::Light, t!("Light (GIANTS)")),
            ]);
        });
        if *a != Appearance::default() {
            if ui.button(t!("{} Reset appearance", icons::ARROW_COUNTER_CLOCKWISE)).clicked() {
                *a = Appearance::default();
            }
        }
    }

    fn navigation(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let keys = &self.draft.keybinds;
        let controls = match self.draft.nav_scheme {
            NavScheme::Giants => t!("Right mouse button + {} to fly", keys.flight_keys()),
            NavScheme::Blender => t!("Middle mouse button to rotate, {} to pan", keys.modifier(crate::keybinds::Gesture::Pan).label()),
        };
        let draft = &mut self.draft;
        card(ui, theme, t!("Camera"), |ui| {
            widgets::segmented_row(ui, theme, t!("Camera controls"), t!("Assignment of the mouse buttons in the 3D window."), &mut draft.nav_scheme, &[
                (NavScheme::Giants, "GIANTS"),
                (NavScheme::Blender, t!("Blender")),
            ]);
            hint(ui, theme, icons::MOUSE, &controls);
            widgets::row_separator(ui, theme);
            row(ui, theme, t!("Navigation speed"), t!("Base speed when flying; can be changed in the viewport with the speed shortcuts."), |ui| {
                egui::ComboBox::from_id_salt("nav-speed")
                    .width(160.0)
                    .selected_text(format!("{} m/s", draft.nav_speed))
                    .show_ui(ui, |ui| {
                        for speed in SPEED_STEPS {
                            ui.selectable_value(&mut draft.nav_speed, speed, format!("{speed} m/s"));
                        }
                    })
                    .response
            });
        });
        card(ui, theme, t!("History"), |ui| {
            row(ui, theme, t!("Undo steps"), t!("1 to 256 steps. Older steps are discarded when reducing."), |ui| {
                ui.add(egui::DragValue::new(&mut draft.undo_steps).range(1..=256))
            });
        });
        card(ui, theme, t!("Object transformation"), |ui| {
            toggle_row(ui, theme, &mut draft.blender_transforms, t!("Blender transformations"), t!("Start in the viewport, optionally enter axis and value. Keys are listed under keyboard shortcuts."));
            widgets::row_separator(ui, theme);
            ui.add_enabled_ui(draft.blender_transforms, |ui| {
                toggle_row(ui, theme, &mut draft.blender_z_up_keys, t!("Z as height key"), t!("Swaps Y and Z for G, R and S. The Z key then controls the height axis Y."));
                widgets::row_separator(ui, theme);
                toggle_row(ui, theme, &mut draft.transform_guides, t!("Show transformation axes"), t!("Shows the active axes during a transformation with G, R or S."));
            });
        });
        let g = &mut draft.gizmo;
        card(ui, theme, t!("Gizmo"), |ui| {
            widgets::segmented_row(ui, theme, t!("Mode"), t!("Which handles the gizmo shows."), &mut g.mode, &[
                (GizmoMode::All, t!("All")),
                (GizmoMode::Translate, t!("Move")),
                (GizmoMode::Rotate, t!("Rotate")),
                (GizmoMode::Scale, t!("Scale##verb")),
            ]);
            widgets::row_separator(ui, theme);
            widgets::segmented_row(ui, theme, t!("Axes"), t!("Orientation of the gizmo axes."), &mut g.space, &[
                (GizmoSpace::Local, GizmoSpace::Local.label()),
                (GizmoSpace::World, GizmoSpace::World.label()),
            ]);
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut g.snap.enabled, t!("Snapping"), t!("Snap to steps while dragging; the snapping key inverts this temporarily."));
            widgets::row_separator(ui, theme);
            row(ui, theme, t!("Snapping steps"), t!("Move, rotate and scale."), |ui| {
                ui.horizontal(|ui| {
                    // Von der rechten Kante aus belegen, damit die visuelle Reihenfolge der Beschreibung entspricht.
                    ui.add(egui::DragValue::new(&mut g.snap.scale).range(0.001..=10.0).speed(0.01).prefix("× "));
                    ui.add(egui::DragValue::new(&mut g.snap.rotate_deg).range(0.1..=180.0).speed(0.5).suffix("°"));
                    ui.add(egui::DragValue::new(&mut g.snap.translate).range(0.001..=1000.0).speed(0.05).suffix(" m"));
                })
                .response
            });
        });
    }

    fn viewport(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let d = &mut self.draft;
        card(ui, theme, t!("Overlays"), |ui| {
            toggle_row(ui, theme, &mut d.show_grid, t!("Ground grid"), t!("Grid at height zero for orientation."));
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.show_axes, t!("Axes"), t!("World axes X, Y and Z at the origin."));
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.show_terrain, t!("Terrain"), t!("Draw terrain in the viewport."));
            widgets::row_separator(ui, theme);
            toggle_row(
                ui,
                theme,
                &mut d.hide_decal_meshes,
                t!("terrainDecal: projection only"),
                t!("With renderedInViewports=\"false\" do not draw the decal mesh itself, only the projection onto the terrain [H]. nonRenderable decals always show only the projection."),
            );
        });
        card(ui, theme, t!("Selection"), |ui| {
            widgets::segmented_row(ui, theme, t!("Appearance"), t!("Color the whole object or show only the triangle edges of the mesh (as in the GIANTS Editor)."), &mut d.selection_display, &[
                (SelectionDisplay::Object, t!("Whole object")),
                (SelectionDisplay::Wireframe, t!("Wireframe")),
            ]);
            widgets::row_separator(ui, theme);
            row(ui, theme, t!("Selection color"), t!("Color of selected objects in the viewport."), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (name, color) in SELECTION_COLORS {
                        if widgets::swatch(ui, theme, color, d.selection_color == color).on_hover_text(i18n::tr(name)).clicked() {
                            d.selection_color = color;
                        }
                    }
                    let mut rgb = [d.selection_color.0, d.selection_color.1, d.selection_color.2];
                    if ui.color_edit_button_srgb(&mut rgb).on_hover_text(t!("Choose own color")).changed() {
                        d.selection_color = Rgb(rgb[0], rgb[1], rgb[2]);
                    }
                })
                .response
            });
        });
        card(ui, theme, t!("View distance"), |ui| {
            toggle_row(ui, theme, &mut d.use_view_distance, t!("Respect view distance of the scene"), t!("Hide objects beyond their clipDistance, as in the game."));
        });
        card(ui, theme, t!("Statistics"), |ui| {
            toggle_row(ui, theme, &mut d.show_polycount, t!("Show statistics"), t!("Transparent text at the top left of the viewport."));
            let s = &mut d.stats_overlay;
            ui.add_enabled_ui(d.show_polycount, |ui| {
                for (value, title, description) in [
                    (&mut s.name, t!("Name"), t!("Name of the selected object.")),
                    (&mut s.distance, t!("Distance"), t!("From the camera to the selected object.")),
                    (&mut s.triangles, t!("Triangles"), t!("Of the selected object and with its subtree, as in the GIANTS Editor.")),
                    (&mut s.vertices, t!("Vertices"), t!("Of the selected object and with its subtree, as in the GIANTS Editor.")),
                    (&mut s.objects, t!("Objects"), t!("Number of shapes with a mesh.")),
                    (&mut s.scene, t!("Whole scene"), t!("Additional column with the totals of the map including loaded references, without terrain and foliage.")),
                    (&mut s.camera, t!("Camera position"), t!("X, Y and Z of the camera.")),
                    (&mut s.rendering, t!("Renderer"), t!("Drawn instances, draw calls, triangles and culling time of the current image.")),
                    (&mut s.foliage, t!("Foliage"), t!("Drawn plants, cells and computing time.")),
                ] {
                    widgets::row_separator(ui, theme);
                    toggle_row(ui, theme, value, title, description);
                }
                widgets::row_separator(ui, theme);
                row(ui, theme, t!("Text color"), t!("The outline becomes light or dark to match."), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (name, color) in STATS_COLORS {
                            if widgets::swatch(ui, theme, color, s.color == color).on_hover_text(i18n::tr(name)).clicked() {
                                s.color = color;
                            }
                        }
                        let mut rgb = [s.color.0, s.color.1, s.color.2];
                        if ui.color_edit_button_srgb(&mut rgb).on_hover_text(t!("Choose own color")).changed() {
                            s.color = Rgb(rgb[0], rgb[1], rgb[2]);
                        }
                    })
                    .response
                });
                widgets::row_separator(ui, theme);
                row(ui, theme, t!("Opacity"), t!("Lower values let more of the scene show through the text."), |ui| {
                    let mut percent = s.opacity * 100.0;
                    let range = stats_overlay::OPACITY.start() * 100.0..=stats_overlay::OPACITY.end() * 100.0;
                    let r = ui.add(egui::Slider::new(&mut percent, range).step_by(5.0).fixed_decimals(0).suffix(" %"));
                    if r.changed() {
                        s.opacity = percent / 100.0;
                    }
                    r
                });
                widgets::row_separator(ui, theme);
                row(ui, theme, t!("Text size"), t!("Relative to the font size of the interface."), |ui| {
                    ui.add(egui::Slider::new(&mut s.scale, stats_overlay::SCALE).step_by(0.05).fixed_decimals(2).suffix(" ×"))
                });
            });
        });
    }

    fn scene(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let d = &mut self.draft;
        card(ui, theme, t!("Materials"), |ui| {
            toggle_row(ui, theme, &mut d.textures, t!("Textures"), t!("Use material textures; off = only colors and numeric values."));
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.normal_maps, t!("Normal Maps"), t!("Surface details from the normal maps."));
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.normal_map_directx, t!("Read normal maps as DirectX (Y−)"), t!("Default: OpenGL convention (Y+), checked for plausibility against the mapUS normal maps [H]."));
        });
        card(ui, theme, t!("Terrain"), |ui| {
            toggle_row(ui, theme, &mut d.terrain_textures, t!("Terrain textures"), t!("Texture layers (weight maps) with height blending; off = single-color terrain."));
            widgets::row_separator(ui, theme);
            let auto = t!("automatic ({})", self.auto_layer.as_deref().unwrap_or("–"));
            let layers = &self.terrain_layers;
            row(ui, theme, t!("Default layer without weight"), t!("For terrain texels where all weight maps are 0. List from the open map."), |ui| {
                egui::ComboBox::from_id_salt("terrain-fallback")
                    .width(200.0)
                    .selected_text(if d.terrain_fallback_layer.is_empty() { auto.clone() } else { d.terrain_fallback_layer.clone() })
                    .height(400.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.terrain_fallback_layer, String::new(), auto.clone());
                        for n in layers {
                            ui.selectable_value(&mut d.terrain_fallback_layer, n.clone(), n);
                        }
                    })
                    .response
            });
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.ground_detail, t!("Field ground"), t!("Field states from the ground density map (cultivated, plowed, sown, fertilizer …) with the OverlayLayer textures."));
            widgets::row_separator(ui, theme);
            row(ui, theme, t!("Ground relief"), t!("Height of ridges, furrows, clods and rocks (displacement + parallax); 0 = flat, 1 = as defined."), |ui| {
                ui.add(egui::Slider::new(&mut d.ground_parallax, 0.0..=3.0).step_by(0.05))
            });
            widgets::row_separator(ui, theme);
            ui.add_enabled_ui(d.ground_detail, |ui| {
                toggle_row(ui, theme, &mut d.plow_share, t!("Plowshare on plowed fields"), t!("Show customLayer of “plowed”. In the game it appears only behind the plow (runtime flag)."));
            });
            widgets::row_separator(ui, theme);
            row(ui, theme, "Terrain-Detail", t!("Subdivision of the terrain chunks near the camera (higher = finer, costs performance)."), |ui| {
                ui.add(egui::Slider::new(&mut d.terrain_detail, 0.5..=4.0).step_by(0.25))
            });
        });
        card(ui, theme, t!("Foliage"), |ui| {
            toggle_row(ui, theme, &mut d.show_foliage, t!("Foliage"), t!("Grass, crops, ground cover and stones from the density maps around the camera."));
            widgets::row_separator(ui, theme);
            row(ui, theme, t!("View distance factor"), t!("Multiplies the viewDistance of the foliage XMLs (1 = as in the game)."), |ui| {
                ui.add(egui::Slider::new(&mut d.foliage_distance, 0.25..=3.0).step_by(0.05))
            });
        });
        card(ui, theme, t!("Placeable preview"), |ui| {
            row(ui, theme, t!("Diagnostics"), t!("Make the masks of the placeable shaders visible. Wind, snow and wetness are in the window “Environment”."), |ui| {
                let labels = [t!("Off"), t!("Moss mask"), t!("Terrain mask"), t!("Previous frame of the animation texture")];
                egui::ComboBox::from_id_salt("placeable-diagnose")
                    .width(240.0)
                    .selected_text(labels[(d.weather[3] as usize).min(3)])
                    .show_ui(ui, |ui| {
                        for (i, l) in labels.iter().enumerate() {
                            ui.selectable_value(&mut d.weather[3], i as f32, *l);
                        }
                    })
                    .response
            });
        });
    }

    fn graphics(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let d = &mut self.draft;
        card(ui, theme, t!("Renderer"), |ui| {
            row(ui, theme, t!("Graphics backend"), t!("Interface to the graphics card."), |ui| {
                egui::ComboBox::from_id_salt("gpu-backend")
                    .width(180.0)
                    .selected_text(d.gpu_backend.label())
                    .show_ui(ui, |ui| {
                        for backend in GpuBackend::ALL {
                            ui.selectable_value(&mut d.gpu_backend, backend, backend.label());
                        }
                    })
                    .response
            });
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.vsync, "VSync", t!("Couples the frame rate to the monitor, prevents tearing."));
            ui.add_space(6.0);
            widgets::callout(ui, theme, icons::INFO, t!("Backend and VSync take effect only on the next start."));
        });
        card(ui, theme, t!("Quality"), |ui| {
            let current = d.active_profile();
            row(ui, theme, t!("Profile"), t!("Sets shadows, foliage view distance, terrain detail and texture size (like View → Profile)."), |ui| {
                let mut picked = None;
                let r = egui::ComboBox::from_id_salt("quality-profile")
                    .width(180.0)
                    .selected_text(current.label())
                    .show_ui(ui, |ui| {
                        for p in QualityProfile::ALL {
                            if ui.selectable_label(current == p, p.label()).clicked() {
                                picked = Some(p);
                            }
                        }
                    })
                    .response;
                if let Some(p) = picked {
                    d.apply_profile(p);
                }
                r
            });
        });
        card(ui, theme, t!("Shadows"), |ui| {
            toggle_row(ui, theme, &mut d.ge_lighting, "GE-Lichtvorschau", t!("Gray background without sky (brightness under Appearance → 3D window), GE light cones and IES approximation. Off for point light shadows, light scattering and full IES directional data."));
            widgets::row_separator(ui, theme);
            toggle_row(ui, theme, &mut d.shadows, t!("Enable shadows"), t!("Shadows of the sun and local lights."));
            ui.add_enabled_ui(d.shadows, |ui| {
                widgets::row_separator(ui, theme);
                row(ui, theme, t!("Resolution"), t!("Edge length of a cascade."), |ui| {
                    egui::ComboBox::from_id_salt("shadow-res")
                        .width(140.0)
                        .selected_text(format!("{} px", d.shadow_resolution))
                        .show_ui(ui, |ui| {
                            for r in [1024u32, 2048, 4096, 8192] {
                                ui.selectable_value(&mut d.shadow_resolution, r, format!("{r} px"));
                            }
                        })
                        .response
                });
                widgets::row_separator(ui, theme);
                row(ui, theme, t!("Shadow distance"), t!("End of the last cascade."), |ui| {
                    ui.add(egui::Slider::new(&mut d.shadow_distance, 100.0..=1500.0).step_by(10.0).suffix(" m"))
                });
                widgets::row_separator(ui, theme);
                toggle_row(ui, theme, &mut d.soft_shadows, t!("Soft shadows"), t!("PCF-filtered shadow edges; off = hard edges (View → Toggle soft shadows)."));
                widgets::row_separator(ui, theme);
                toggle_row(ui, theme, &mut d.shadow_foliage, t!("Foliage casts shadows"), t!("Grass/crops in the two near cascades (costs performance)."));
            });
        });
        card(ui, theme, t!("Textures"), |ui| {
            row(ui, theme, t!("Maximum texture size"), t!("Larger mip levels are skipped and save graphics memory."), |ui| {
                egui::ComboBox::from_id_salt("texture-size")
                    .width(140.0)
                    .selected_text(format!("{} px", d.texture_max_size))
                    .show_ui(ui, |ui| {
                        for size in TEXTURE_SIZES {
                            ui.selectable_value(&mut d.texture_max_size, size, format!("{size} px"));
                        }
                    })
                    .response
            });
            widgets::row_separator(ui, theme);
            if ui.button(t!("{} Reload textures and shaders now", icons::ARROW_CLOCKWISE)).clicked() {
                self.pending = Some(Action::ReloadTextures);
            }
        });
        let d = &mut self.draft;
        card(ui, theme, t!("Texture Streaming"), |ui| {
            toggle_row(ui, theme, &mut d.texture_streaming, t!("Texture Streaming"), t!("Load textures only as sharp as the distance requires. Off = all textures completely."));
            widgets::row_separator(ui, theme);
            ui.add_enabled_ui(d.texture_streaming, |ui| {
                row(ui, theme, t!("Streaming budget"), t!("Textures may use at most this much graphics memory. If it is not enough, they get evenly blurrier."), |ui| {
                    let mut gb = d.texture_budget_mb as f32 / 1024.0;
                    let (min, max) = (*TEXTURE_BUDGET.start() as f32 / 1024.0, *TEXTURE_BUDGET.end() as f32 / 1024.0);
                    let r = ui.add(egui::Slider::new(&mut gb, min..=max).step_by(0.5).fixed_decimals(1).suffix(" GB"));
                    if r.changed() {
                        d.texture_budget_mb = (gb * 1024.0).round() as u32;
                    }
                    r
                });
            });
        });
        let d = &mut self.draft;
        card(ui, theme, t!("Performance"), |ui| {
            toggle_row(ui, theme, &mut d.continuous_repaint, t!("Render continuously"), t!("Redraw every frame, even without changes (benchmark)."));
        });
    }

    fn paths(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let d = &mut self.draft;
        card(ui, theme, t!("Base game##install"), |ui| {
            ui.label(RichText::new(t!("Base game path")).color(theme.text_strong.c()));
            ui.label(RichText::new(t!("Installation folder of Farming Simulator 25 (contains the folder `data`).")).small().color(theme.text_weak.c()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let mut text = d.game_dir.display().to_string();
                let buttons = 230.0;
                let edit = egui::TextEdit::singleline(&mut text).desired_width((ui.available_width() - buttons).max(160.0)).hint_text(scene::paths::DEFAULT_GAME_DIR);
                if ui.add(edit).on_hover_text(t!("Path to the game folder")).changed() {
                    d.game_dir = PathBuf::from(text.trim());
                }
                if ui.button(t!("{} Browse…", icons::FOLDER_OPEN)).clicked() {
                    let dialog = crate::file_dialog::with_dir(crate::file_dialog::FileDialog::new().set_title(t!("Choose base game folder")), &d.game_dir);
                    if let Some(p) = dialog.pick_folder() {
                        d.game_dir = normalize_game_dir(&p);
                    }
                }
                let default = Path::new(scene::paths::DEFAULT_GAME_DIR);
                if ui.add_enabled(d.game_dir != default, egui::Button::new(t!("Default"))).on_hover_text(scene::paths::DEFAULT_GAME_DIR).clicked() {
                    d.game_dir = default.to_path_buf();
                }
            });
            ui.add_space(6.0);
            match game_dir_status(&d.game_dir) {
                Ok(n) => hint(ui, theme, icons::CHECK_CIRCLE, &t!("Shader folder found ({n} shaders): {}", shader_dir(&d.game_dir).display())),
                Err(e) => widgets::callout(ui, theme, icons::WARNING, &e),
            }
        });
        widgets::callout(ui, theme, icons::INFO, t!("The base game is only read; saving into this folder is blocked. Referenced i3ds of an open map follow only after reopening."));
        let d = &mut self.draft;
        card(ui, theme, "Farming Simulator 22", |ui| {
            ui.label(t!("Game folder for converting FS22 mods (optional)"));
            ui.horizontal(|ui| {
                let mut text = d.fs22_dir.display().to_string();
                if ui.add(egui::TextEdit::singleline(&mut text).desired_width((ui.available_width()-230.0).max(160.0))).changed() {
                    d.fs22_dir = PathBuf::from(text.trim());
                }
                if ui.button(t!("{} Browse…", icons::FOLDER_OPEN)).clicked() {
                    let dialog = crate::file_dialog::with_dir(crate::file_dialog::FileDialog::new().set_title(t!("Choose FS22 game folder or data")), &d.fs22_dir);
                    if let Some(p) = dialog.pick_folder() {
                        d.fs22_dir = normalize_game_dir(&p);
                    }
                }
                if ui.button(t!("Detect")).clicked() {
                    d.fs22_dir = crate::config::detect_fs22(&d.game_dir);
                }
            });
            let dir = normalize_game_dir(&d.fs22_dir);
            if dir == d.game_dir || game_dir_status(&dir).is_err() {
                widgets::callout(ui, theme, icons::WARNING, t!("FS22 data folder is missing or is the same as FS25. Missing textures cannot be copied then."));
            } else {
                hint(ui, theme, icons::CHECK_CIRCLE, &t!("FS22 data folder found · {}", dir.join("data").display()));
            }
        });
        card(ui, theme, t!("Blender"), |ui| {
            ui.label(RichText::new("blender.exe").color(theme.text_strong.c()));
            ui.label(
                RichText::new(t!("Empty = automatically the latest installation (Steam libraries, Program Files). Used by File → Open in Blender."))
                    .small()
                    .color(theme.text_weak.c()),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let mut text = d.blender_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                let edit = egui::TextEdit::singleline(&mut text).desired_width((ui.available_width() - 230.0).max(160.0)).hint_text(t!("automatic"));
                if ui.add(edit).changed() {
                    let t = text.trim();
                    d.blender_path = (!t.is_empty()).then(|| PathBuf::from(t));
                }
                if ui.button(t!("{} Browse…", icons::FOLDER_OPEN)).clicked() {
                    let start = d.blender_path.clone().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("C:/Program Files"));
                    let dialog = crate::file_dialog::with_dir(crate::file_dialog::FileDialog::new().set_title(t!("Choose blender.exe")).add_filter(t!("Blender"), &["exe"]), &start);
                    if let Some(p) = dialog.pick_file() {
                        d.blender_path = Some(p);
                    }
                }
                if ui.add_enabled(d.blender_path.is_some(), egui::Button::new(t!("Automatic"))).clicked() {
                    d.blender_path = None;
                }
            });
            if let Some(p) = &d.blender_path {
                if !p.is_file() {
                    widgets::callout(ui, theme, icons::WARNING, t!("File not found – searching automatically."));
                }
            }
        });
        card(ui, theme, t!("Check mods"), |ui| {
            let small = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).small().color(theme.text_weak.c()));
            ui.label(RichText::new("TestRunner_public.exe").color(theme.text_strong.c()));
            small(ui, t!("Checking tool from GIANTS, free from the GDN. The Mod Data window starts it with “Check mod”."));
            ui.push_id("test-runner", |ui| program_row(ui, &mut d.test_runner, t!("not set up"), t!("Clear"), t!("Choose TestRunner_public.exe")));
            if d.test_runner.as_ref().is_some_and(|p| !p.is_file()) {
                widgets::callout(ui, theme, icons::WARNING, t!("File not found"));
            }
            ui.add_space(6.0);
            ui.label(RichText::new(t!("GIANTS Editor for the TestRunner")).color(theme.text_strong.c()));
            small(ui, t!("Empty = automatically the latest installed 10.0.x. Newer versions like 10.5.x belong to other games."));
            ui.push_id("giants-editor", |ui| program_row(ui, &mut d.giants_editor, t!("automatic"), t!("Automatic"), t!("Choose editor.exe")));
            if d.giants_editor.as_ref().is_some_and(|p| !p.is_file()) {
                widgets::callout(ui, theme, icons::WARNING, t!("File not found – searching automatically."));
            }
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let Self { draft, scripts, icons: cache, .. } = self;
        let tb = &mut draft.toolbar;
        card(ui, theme, t!("Display"), |ui| {
            toggle_row(ui, theme, &mut tb.visible, t!("Show toolbar"), t!("Actions that are not possible are greyed out in the bar."));
        });
        card(ui, theme, t!("Own icons"), |ui| {
            ui.label(RichText::new(t!("Put PNG files (preferably square, e.g. 64 × 64) into the icon folder and then choose them via the icon button of the entry.")).small().color(theme.text_weak.c()));
            ui.horizontal(|ui| {
                if ui.button(t!("{} Open icon folder", icons::FOLDER_OPEN)).clicked() {
                    match toolbar_icons::open_user_dir() {
                        Ok(dir) => tracing::info!("{}", t!("Icon folder: {}", dir.display())),
                        Err(e) => tracing::error!("{}", t!("Icon folder: {e}")),
                    }
                }
                if ui.button(t!("{} Read again", icons::ARROWS_CLOCKWISE)).on_hover_text(t!("After changing a file")).clicked() {
                    *cache = IconCache::default();
                }
            });
        });
        let (mut shift, mut remove, mut add, mut choose) = (None, None, None, None);
        // Icon-Button (öffnet die Auswahl) und Beschriftung eines Eintrags.
        let mut item_row = |ui: &mut egui::Ui, tb: &ToolbarConfig, item: &ToolbarItem, choose: &mut Option<(String, Option<String>)>| {
            if *item == ToolbarItem::Separator {
                ui.label(RichText::new(t!("{}  Separator", icons::LINE_VERTICAL)).color(theme.text_weak.c()));
                return;
            }
            let size = theme.font_size + 3.0;
            let button = match cache.resolve(ui.ctx(), tb, item) {
                Icon::Glyph(glyph) => egui::Button::new(RichText::new(glyph).size(size).color(theme.accent_text())),
                Icon::Image(texture) => egui::Button::image(egui::Image::new(&texture).fit_to_exact_size(egui::vec2(size, size))),
            };
            let picker = egui::containers::menu::MenuButton::from_button(button.min_size(egui::vec2(28.0, 0.0))).ui(ui, |ui| {
                ui.set_max_width(300.0);
                let key = item.key();
                if ui.button(t!("Default symbol")).clicked() {
                    *choose = Some((key.clone(), None));
                    ui.close();
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for (name, glyph) in SYMBOLS {
                        if ui.button(RichText::new(*glyph).size(size)).on_hover_text(*name).clicked() {
                            *choose = Some((key.clone(), Some(format!("{SYMBOL}{name}"))));
                            ui.close();
                        }
                    }
                });
                let files = toolbar_icons::user_dir().map(|d| toolbar_icons::files_in(&d)).unwrap_or_default();
                if !files.is_empty() {
                    ui.separator();
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for file in files {
                            let reference = format!("{FILE}{file}");
                            let image = cache.resolve_in(ui.ctx(), toolbar_icons::user_dir().as_deref(), Some(&reference));
                            let button = match &image {
                                Some(Icon::Image(t)) => egui::Button::image_and_text(egui::Image::new(t).fit_to_exact_size(egui::vec2(size, size)), file.as_str()),
                                _ => egui::Button::new(file.as_str()),
                            };
                            if ui.add(button).clicked() {
                                *choose = Some((key.clone(), Some(reference)));
                                ui.close();
                            }
                        }
                    });
                }
            });
            picker.0.on_hover_text(t!("Choose icon"));
            match item {
                ToolbarItem::Script(key) => match scripts.iter().find(|s| s.key == *key) {
                    Some(s) => ui.label(&s.script.name).on_hover_text(&s.script.description),
                    None => ui.label(RichText::new(t!("{key} (not found)")).color(theme.text_weak.c())),
                },
                item => ui.label(item.label()),
            };
        };
        let plus_row = |ui: &mut egui::Ui| {
            ui.set_min_height(ui.spacing().interact_size.y + 4.0);
            let clicked = ui.small_button(icons::PLUS).on_hover_text(t!("Append at the end")).clicked();
            ui.add_space(4.0);
            clicked
        };
        ui.columns(2, |cols| {
            let count = tb.items.len();
            card(&mut cols[0], theme, t!("In the bar"), |ui| {
                for (i, item) in tb.items.iter().enumerate() {
                    ui.push_id(("toolbar-item", i), |ui| {
                        ui.horizontal(|ui| {
                            ui.set_min_height(ui.spacing().interact_size.y + 4.0);
                            if ui.small_button(icons::X).on_hover_text(t!("Remove")).clicked() {
                                remove = Some(i);
                            }
                            if ui.add_enabled(i > 0, egui::Button::new(icons::ARROW_UP).small()).on_hover_text(t!("To the left")).clicked() {
                                shift = Some((i, -1));
                            }
                            if ui.add_enabled(i + 1 < count, egui::Button::new(icons::ARROW_DOWN).small()).on_hover_text(t!("To the right")).clicked() {
                                shift = Some((i, 1));
                            }
                            ui.add_space(4.0);
                            item_row(ui, tb, item, &mut choose);
                        });
                    });
                }
                if count == 0 {
                    ui.label(RichText::new(t!("(empty)")).color(theme.text_weak.c()));
                }
            });
            card(&mut cols[1], theme, t!("Available"), |ui| {
                for item in tb.available() {
                    ui.push_id(("toolbar-available", item.key()), |ui| {
                        ui.horizontal(|ui| {
                            if plus_row(ui) {
                                add = Some(item.clone());
                            }
                            item_row(ui, tb, &item, &mut choose);
                        });
                    });
                }
                ui.add_space(8.0);
                if ui.add_enabled(*tb != ToolbarConfig::default(), egui::Button::new(t!("{} Restore defaults", icons::ARROW_COUNTER_CLOCKWISE))).clicked() {
                    *tb = ToolbarConfig::default();
                }
            });
            card(&mut cols[1], theme, t!("Scripts"), |ui| {
                for entry in scripts.iter() {
                    let item = ToolbarItem::Script(entry.key.clone());
                    if tb.items.contains(&item) {
                        continue;
                    }
                    ui.push_id(("toolbar-script", &entry.key), |ui| {
                        ui.horizontal(|ui| {
                            if plus_row(ui) {
                                add = Some(item.clone());
                            }
                            ui.label(&entry.script.name).on_hover_text(&entry.script.description);
                        });
                    });
                }
            });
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
        if let Some((key, reference)) = choose {
            match reference {
                Some(reference) => tb.icons.insert(key, reference),
                None => tb.icons.remove(&key),
            };
        }
    }

    fn keybind_toolbar(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(icons::MAGNIFYING_GLASS).size(theme.font_size + 2.0).color(theme.text_weak.c()));
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.keybind_search)
                    .hint_text(t!("Search action or shortcut …"))
                    .desired_width(240.0)
                    .min_size(egui::vec2(0.0, ui.spacing().interact_size.y + 4.0))
                    .id_salt("keybind-search"),
            );
            if search.gained_focus() || search.changed() {
                self.recording = None;
            }
            if search.changed() {
                self.keyboard.clear_selection();
            }
            if !self.keybind_search.is_empty() && ui.button(t!("Clear")).clicked() {
                self.keybind_search.clear();
                self.keyboard.clear_selection();
                search.request_focus();
            }
            ui.add_space(8.0);
            if ui.toggle_value(&mut self.keyboard.visible, t!("Show keyboard")).changed() {
                self.recording = None;
                ui.ctx().request_repaint();
            }
            if ui.add_enabled(!self.draft.keybinds.is_default(), egui::Button::new(t!("Reset all to default"))).clicked() {
                self.draft.keybinds = Keybinds::default();
                self.recording = None;
                self.keybind_error = None;
            }
        });
    }

    fn keyboard_section(&mut self, ui: &mut egui::Ui, theme: &Theme, max_height: f32) -> (Vec<Command>, Option<Command>, bool) {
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
        ui.add_space(6.0);
        let next = ui
            .horizontal(|ui| {
                ui.set_min_height(ui.spacing().interact_size.y.max(24.0));
                let Some(key) = selection else {
                    ui.label(RichText::new(t!("Click a key to see its assignments.")).color(theme.text_weak.c()));
                    return false;
                };
                ui.label(RichText::new(t!("Key {}", key.label)).strong().color(theme.text_strong.c()));
                if matches.is_empty() {
                    ui.label(key.status());
                } else if matches.len() == 1 {
                    ui.label(t!("1 assignment"));
                } else {
                    ui.label(t!("{} assignments", matches.len()));
                    return ui.button(t!("Next assignment")).clicked();
                }
                false
            })
            .inner;
        if next {
            self.keyboard_match = (self.keyboard_match + 1) % matches.len();
        }
        ui.add_space(4.0);
        let jump = if changed || next { matches.get(self.keyboard_match).copied() } else { None };
        (matches, jump, changed && selection.is_none())
    }

    fn keybinds(&mut self, ui: &mut egui::Ui, theme: &Theme, matches: &[Command], jump: Option<Command>) {
        let query = search_text(&self.keybind_search);
        let mut found = false;
        for &(heading, commands, gestures) in GROUPS {
            let heading = i18n::tr(heading);
            let keys = &self.draft.keybinds;
            let commands: Vec<_> = commands
                .iter()
                .copied()
                .filter(|command| {
                    let shortcut = keys.text(*command);
                    self.keyboard.matches_command(keys.key(*command)) && (matches.contains(command) || search_matches(&query, heading, command.label(), &shortcut))
                })
                .collect();
            let gestures: Vec<_> = gestures
                .iter()
                .copied()
                .filter(|gesture| {
                    let modifier = keys.modifier(*gesture);
                    self.keyboard.matches_gesture(modifier) && search_matches(&query, heading, gesture.label(), modifier.label())
                })
                .collect();
            if commands.is_empty() && gestures.is_empty() {
                continue;
            }
            found = true;
            card(ui, theme, heading, |ui| {
                let mut first = true;
                for command in commands {
                    if !std::mem::take(&mut first) {
                        widgets::row_separator(ui, theme);
                    }
                    let frame = if matches.contains(&command) {
                        let active = matches.get(self.keyboard_match) == Some(&command);
                        egui::Frame::new()
                            .fill(theme.selection_fill(theme.bg_card).gamma_multiply(if active { 1.0 } else { 0.55 }))
                            .corner_radius(theme.control_radius())
                            .inner_margin(egui::Margin::symmetric(6, 2))
                    } else {
                        egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 2))
                    };
                    let row = ui.push_id(command, |ui| {
                        frame.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.set_min_height(ui.spacing().interact_size.y + 4.0);
                                let label = ui.label(RichText::new(command.label()).color(theme.text_strong.c()));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let recording = self.recording == Some(command);
                                    let current = self.draft.keybinds.key(command);
                                    let default = command.default_key();
                                    let reset = egui::Button::new(RichText::new(icons::ARROW_COUNTER_CLOCKWISE)).frame_when_inactive(false);
                                    if ui.add_enabled(current != default, reset).on_hover_text(t!("Reset this shortcut to default")).clicked() {
                                        self.recording = None;
                                        self.keybind_error = self.draft.keybinds.set_key(command, default).err().map(|message| (command, message));
                                    }
                                    let shortcut = if recording { t!("Press a key …").into() } else { self.draft.keybinds.text(command) };
                                    let text = RichText::new(shortcut).monospace().color(if recording { theme.on_accent() } else { theme.text_strong.c() });
                                    let mut button = egui::Button::new(text).min_size(egui::vec2(150.0, ui.spacing().interact_size.y + 2.0));
                                    if recording {
                                        button = button.fill(theme.accent.c());
                                    } else {
                                        button = button.fill(theme.bg_input.c()).stroke(egui::Stroke::new(1.0, theme.border.c()));
                                    }
                                    let response = ui.add(button).labelled_by(label.id).on_hover_text(if recording {
                                        t!("Click to cancel recording")
                                    } else {
                                        t!("Click to change the shortcut")
                                    });
                                    if response.clicked() {
                                        self.recording = (!recording).then_some(command);
                                        self.keybind_error = None;
                                    }
                                });
                            });
                            if let Some((_, error)) = self.keybind_error.as_ref().filter(|(row, _)| *row == command) {
                                ui.label(RichText::new(format!("{} {error}", icons::WARNING_CIRCLE)).color(theme.error.c()));
                            }
                        });
                    });
                    if jump == Some(command) {
                        row.response.scroll_to_me(Some(egui::Align::Center));
                    }
                }
                for gesture in gestures {
                    if !std::mem::take(&mut first) {
                        widgets::row_separator(ui, theme);
                    }
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_min_height(ui.spacing().interact_size.y + 4.0);
                            let label = ui.label(RichText::new(gesture.label()).color(theme.text_strong.c()));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.add_space(ui.spacing().interact_size.y + 6.0);
                                let mut modifier = self.draft.keybinds.modifier(gesture);
                                egui::ComboBox::from_id_salt(gesture)
                                    .width(150.0)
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
                    });
                }
            });
        }
        if !found {
            ui.label(RichText::new(t!("No matching shortcuts found.")).color(theme.text_weak.c()));
        }
    }
}

const FOOTER_PADDING: f32 = 12.0;

/// Eingabe für ein Programm: Pfad, Durchsuchen, Zurücksetzen.
fn program_row(ui: &mut egui::Ui, path: &mut Option<PathBuf>, empty: &str, reset: &str, title: &str) {
    ui.horizontal(|ui| {
        let mut text = path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let edit = egui::TextEdit::singleline(&mut text).desired_width((ui.available_width() - 230.0).max(160.0)).hint_text(empty);
        if ui.add(edit).changed() {
            let t = text.trim().trim_matches('"');
            *path = (!t.is_empty()).then(|| PathBuf::from(t));
        }
        if ui.button(t!("{} Browse…", icons::FOLDER_OPEN)).clicked() {
            let mut dialog = crate::file_dialog::FileDialog::new().set_title(title).add_filter(t!("Program"), &["exe"]);
            if let Some(dir) = path.as_ref().and_then(|p| p.parent()) {
                dialog = crate::file_dialog::with_dir(dialog, dir);
            }
            if let Some(p) = dialog.pick_file() {
                *path = Some(p);
            }
        }
        if ui.add_enabled(path.is_some(), egui::Button::new(reset)).clicked() {
            *path = None;
        }
    });
}

/// Shader-Ordner des Basisspiels.
pub fn shader_dir(game_dir: &Path) -> PathBuf {
    game_dir.join("data").join("shaders")
}

/// Anzahl der Shader-XMLs im Shader-Ordner, sonst eine Meldung für den Nutzer.
fn game_dir_status(game_dir: &Path) -> Result<usize, String> {
    if game_dir.as_os_str().is_empty() {
        return Err(t!("No path given.").into());
    }
    let dir = shader_dir(game_dir);
    let entries = std::fs::read_dir(&dir).map_err(|_| t!("Not a base game folder: {} is missing.", dir.display()))?;
    Ok(entries.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("xml"))).count())
}

/// Wurde der `data`-Ordner selbst gewählt, gilt sein Elternordner als Spielordner.
fn normalize_game_dir(picked: &Path) -> PathBuf {
    let is_data = picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case("data"));
    match picked.parent() {
        Some(parent) if is_data && picked.join("shaders").is_dir() && !shader_dir(picked).is_dir() => parent.to_path_buf(),
        _ => picked.to_path_buf(),
    }
}

fn search_text(text: &str) -> String {
    text.to_lowercase()
        .replace("steuerung", "ctrl")
        .replace("strg", "ctrl")
        .replace("umschalt", "shift")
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
    use crate::theme::ThemeKind;

    fn frame(
        ctx: &egui::Context,
        window: &mut SettingsWindow,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Action>) {
        let mut action = None;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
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

    pub(super) fn click(ctx: &egui::Context, window: &mut SettingsWindow, label: &str) -> Option<Action> {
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
    fn navigation_segments_fit_their_cards_and_end_at_the_last_option() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.appearance.font_size = *FONT_SIZES.end();
        config.nav_scheme = NavScheme::Blender;
        config.gizmo.mode = GizmoMode::Scale;
        config.gizmo.space = GizmoSpace::World;
        let theme = config.theme();
        theme.apply(&ctx);
        let mut window = SettingsWindow::new(&config);

        for width in [350.0, 760.0] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1200.0))),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| window.navigation(ui, &theme));
            let rects = |fill| {
                output.shapes.iter().filter_map(move |shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
                    _ => None,
                })
            };
            let cards: Vec<_> = rects(theme.bg_card.c()).collect();
            let groups: Vec<_> = rects(theme.bg_input.c()).collect();
            assert_eq!(cards.len(), 4);
            assert!(cards[1].contains(text_position(&output, "Undo steps")));
            assert_eq!(groups.len(), 3, "Auswahlgruppen bei {width} pt: {groups:?}");
            for card in &cards {
                assert!(card.right() <= width + 1.0, "Karte ragt bei {width} pt hinaus: {card:?}");
            }
            for ((group, card), label) in groups.iter().zip([cards[0], cards[3], cards[3]])
                .zip(["Blender", "Scale", "World"])
            {
                assert!(
                    (card.right() - group.right() - 15.0).abs() <= 1.0,
                    "{label} bei {width} pt: Karte {card:?}, Auswahlgruppe {group:?}"
                );
                let center = text_position(&output, label);
                let button = rects(theme.accent.c()).find(|rect| rect.contains(center)).expect(label);
                assert!(group.contains_rect(button));
                assert!(group.right() - button.right() <= 5.0, "Leerraum hinter {label}");
            }
        }
    }

    #[test]
    fn window_follows_the_mouse_without_drift() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        let id = egui::Id::new("editor-settings");
        let mut frame = |events: Vec<egui::Event>| {
            let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1800.0, 1200.0))), events, ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(1.25);
            let _ = ctx.run_ui(input, |ui| {
                window.show(ui.ctx());
            });
            ctx.memory(|m| m.area_rect(id)).unwrap().min
        };
        for _ in 0..4 {
            frame(vec![]);
        }
        let origin = frame(vec![]);
        let grab = origin + egui::vec2(300.0, 24.0);
        frame(vec![egui::Event::PointerMoved(grab)]);
        frame(vec![egui::Event::PointerButton { pos: grab, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
        for i in 1..=300 {
            let mouse = egui::vec2(-0.31, 0.23) * i as f32;
            let moved = frame(vec![egui::Event::PointerMoved(grab + mouse)]) - origin;
            assert!(i < 30 || (moved - mouse).length() < 1.2, "Frame {i}: Maus {mouse:?}, Fenster {moved:?}");
        }
    }

    #[test]
    fn navigation_saves_the_blender_transform_switches() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Navigation");
        click(&ctx, &mut window, "Z as height key");
        click(&ctx, &mut window, "Show transformation axes");
        click(&ctx, &mut window, "Blender transformations");
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Einstellungen wurden nicht übernommen");
        };
        settings.write_to(&mut config);
        assert!(!config.blender_transforms);
        assert!(config.blender_z_up_keys);
        assert!(!config.transform_guides);
    }

    #[test]
    fn dialog_moves_with_its_title_bar() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        frame(&ctx, &mut window, Vec::new());
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let start = text_position(&output, "Settings");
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

        let actual = text_position(&output, "Settings");
        assert!(
            actual.distance(end) < 2.0,
            "Titelleiste bei {actual:?}, erwartet {end:?}"
        );
        assert!(matches!(
            click(&ctx, &mut window, "Cancel"),
            Some(Action::Cancel)
        ));
    }

    #[test]
    fn dialog_resizes_from_the_bottom_right() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        let id = egui::Id::new("editor-settings").with("resize");
        for _ in 0..4 {
            frame(&ctx, &mut window, Vec::new());
        }
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let title = text_position(&output, "Settings");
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

        assert!(window.dialog_size.is_some());
        assert!(text_position(&output, "Settings").distance(title) < 2.0);
        let grip = ctx.read_response(id).unwrap().rect.center();
        assert!(
            grip.x > start.x + 30.0 && grip.y > start.y + 35.0,
            "{grip:?}"
        );
    }

    #[test]
    fn viewport_page_saves_selection_display() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Viewport").is_none());
        assert!(click(&ctx, &mut window, "Wireframe").is_none());
        assert_eq!(window.draft.selection_display, SelectionDisplay::Wireframe);
        window.draft.selection_color = SELECTION_COLORS[2].1;
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Erwartet wurde der bestätigte Einstellungsentwurf");
        };
        settings.write_to(&mut config);
        assert_eq!(config.selection_display, SelectionDisplay::Wireframe);
        assert_eq!(config.selection_color, SELECTION_COLORS[2].1);
    }

    #[test]
    fn undo_limit_roundtrips_and_clamps() {
        let mut config = AppConfig::default();
        assert_eq!(config.undo_steps, 32);
        for (requested, expected) in [(0, 1), (64, 64), (256, 256), (999, 256)] {
            let mut draft = Settings::from(&config);
            draft.undo_steps = requested;
            draft.write_to(&mut config);
            let restored: AppConfig = ron::from_str(&ron::to_string(&config).unwrap()).unwrap();
            assert_eq!(restored.undo_steps, expected);
        }
    }

    #[test]
    fn dialog_applies_only_the_saved_draft() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.active_workspace = "Fahrzeuglayout".into();
        config.theme().apply(&ctx);

        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Viewport").is_none());
        assert!(click(&ctx, &mut window, "Ground grid").is_none());
        assert!(!window.draft.show_grid);
        assert!(matches!(
            click(&ctx, &mut window, "Cancel"),
            Some(Action::Cancel)
        ));
        assert!(config.show_grid);

        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Viewport").is_none());
        assert!(click(&ctx, &mut window, "Ground grid").is_none());
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Erwartet wurde der bestätigte Einstellungsentwurf");
        };
        settings.write_to(&mut config);
        assert!(!config.show_grid);
        assert_eq!(config.active_workspace, "Fahrzeuglayout");
    }

    #[test]
    fn paths_page_validates_and_saves_the_basegame_path() {
        let dir = std::env::temp_dir().join(format!("be-gamedir-{}", std::process::id()));
        let shaders = dir.join("data").join("shaders");
        std::fs::create_dir_all(&shaders).unwrap();
        std::fs::write(shaders.join("a.xml"), "").unwrap();
        std::fs::write(shaders.join("b.XML"), "").unwrap();
        std::fs::write(shaders.join("c.txt"), "").unwrap();
        assert_eq!(game_dir_status(&dir), Ok(2));
        assert!(game_dir_status(&dir.join("nope")).is_err());
        assert!(game_dir_status(Path::new("")).is_err());
        assert_eq!(normalize_game_dir(&dir.join("data")), dir, "data-Ordner gewählt → Spielordner");
        assert_eq!(normalize_game_dir(&dir), dir);

        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        assert_eq!(config.game_dir, Path::new(scene::paths::DEFAULT_GAME_DIR));
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Paths").is_none());
        window.draft.game_dir = dir.clone();
        let fs22 = dir.with_extension("ls22");
        std::fs::create_dir_all(fs22.join("data/shaders")).unwrap();
        window.draft.fs22_dir = fs22.join("data");
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Entwurf wird gespeichert");
        };
        settings.write_to(&mut config);
        assert_eq!(config.game_dir, dir);
        assert_eq!(config.fs22_dir, fs22);
        assert!(config.paths().is_protected(&fs22.join("data/test.i3d")));
        let saved = dir.join("paths.ron");
        config.save_to(&saved).unwrap();
        assert_eq!(AppConfig::load_from(&saved).unwrap().unwrap().fs22_dir, fs22);
        let _ = std::fs::remove_dir_all(&fs22);
        assert_eq!(config.paths().data_dir, dir.join("data"));
        assert!(config.paths().is_protected(&shaders.join("a.xml")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toolbar_tab_customizes_the_draft_and_saves_it() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Toolbar").is_none());
        assert!(click(&ctx, &mut window, "Show toolbar").is_none());
        assert!(!window.draft.toolbar.visible);
        window.draft.toolbar.remove(0);
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Entwurf wird gespeichert");
        };
        settings.write_to(&mut config);
        assert!(!config.toolbar.visible);
        assert_eq!(config.toolbar.available(), [ToolbarItem::Separator, ToolbarItem::New]);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Toolbar").is_none());
        assert!(click(&ctx, &mut window, &format!("{} Restore defaults", icons::ARROW_COUNTER_CLOCKWISE)).is_none());
        assert_eq!(window.draft.toolbar.items, ToolbarConfig::default().items);
    }

    #[test]
    fn keybind_tab_records_rejects_conflicts_and_saves() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Keyboard shortcuts").is_none());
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
            "{} is already assigned to “Save”.",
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
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Erwartet wurde der bestätigte Tastenkürzelentwurf");
        };
        settings.write_to(&mut config);
        assert_eq!(config.keybinds.key(Command::Open), shortcut);
    }

    #[test]
    fn search_matches_actions_and_key_combinations() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Keyboard shortcuts");
        click(&ctx, &mut window, "Search action or shortcut …");
        let (output, _) = frame(
            &ctx,
            &mut window,
            vec![egui::Event::Text("Ctrl + O".into())],
        );
        let _ = text_position(&output, "Open");
        assert!(!output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Copy selection")
        }));
        assert!(search_matches(
            "save as",
            "File",
            "Save as",
            "Ctrl+Shift+S"
        ));
    }

    #[test]
    fn window_keeps_its_size_on_every_page() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        let mut sizes = Vec::new();
        for page in Page::ALL {
            window.page = page;
            frame(&ctx, &mut window, Vec::new());
            frame(&ctx, &mut window, Vec::new());
            let rect = ctx.memory(|m| m.area_rect(egui::Id::new("editor-settings"))).expect("Dialog");
            sizes.push(rect.size());
        }
        window.keyboard.visible = true;
        window.page = Page::Keybinds;
        frame(&ctx, &mut window, Vec::new());
        frame(&ctx, &mut window, Vec::new());
        sizes.push(ctx.memory(|m| m.area_rect(egui::Id::new("editor-settings"))).unwrap().size());
        for size in &sizes {
            assert!((*size - sizes[0]).length() < 1.5, "{sizes:?}");
        }
        // Plus Fensterrahmen.
        assert!((sizes[0] - DEFAULT_SIZE).length() < 4.0, "{:?}", sizes[0]);
    }

    #[test]
    fn appearance_is_previewed_and_only_saved_on_confirm() {
        let ctx = egui::Context::default();
        let mut config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Midnight").is_none());
        assert_eq!(window.preview_theme().kind, ThemeKind::Black);
        assert_eq!(config.theme().kind, ThemeKind::Graphite);
        assert!(matches!(click(&ctx, &mut window, "Cancel"), Some(Action::Cancel)));

        let mut window = SettingsWindow::new(&config);
        assert!(click(&ctx, &mut window, "Light").is_none());
        window.draft.appearance.accent = ACCENTS[4].1;
        let Some(Action::Save(settings)) = click(&ctx, &mut window, "Save") else {
            panic!("Darstellung wird gespeichert");
        };
        settings.write_to(&mut config);
        assert_eq!(config.appearance.theme, ThemeKind::Light);
        assert_eq!(config.theme().accent, ACCENTS[4].1);
    }

    #[test]
    fn keyboard_keys_stay_square_on_wide_dialogs() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        window.page = Page::Keybinds;
        window.keyboard.visible = true;
        // Vom Nutzer breit aufgezogener Dialog.
        window.dialog_size = Some(egui::vec2(2300.0, 760.0));
        let wide = |ctx: &egui::Context, window: &mut SettingsWindow| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2400.0, 900.0))),
                ..Default::default()
            };
            let mut out = None;
            let output = ctx.run_ui(input, |_| out = window.show(ctx));
            output
        };
        wide(&ctx, &mut window);
        let output = wide(&ctx, &mut window);
        // Taste "Q" finden und ihr Rechteck über das umgebende Button-Rechteck abschätzen.
        let q = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Q" => Some(t.visual_bounding_rect().center()),
                _ => None,
            })
            .expect("Q-Taste");
        let cap = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.contains(q) && r.rect.width() < 120.0 => Some(r.rect),
                _ => None,
            })
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .expect("Tastenrahmen");
        let ratio = cap.width() / cap.height();
        assert!((0.8..1.25).contains(&ratio), "Taste {cap:?} ist verzerrt ({ratio})");
    }

    #[test]
    fn graphics_page_shows_the_streaming_budget() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        let theme = config.theme();
        let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 3000.0))), ..Default::default() };
        let mut output = None;
        for _ in 0..3 {
            output = Some(ctx.run_ui(input(), |ui| window.graphics(ui, &theme)));
        }
        let output = output.unwrap();
        let has = |t: &str| output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(x) if x.galley.text() == t));
        assert!(has("Streaming budget") && has("Texture Streaming"));
        assert!(!has("Verhalten"));
    }

    #[test]
    fn texture_streaming_settings_are_saved_and_clamped() {
        let mut config = AppConfig::default();
        assert_eq!(config.streaming_budget(), Some(4 << 30), "Standard: an, 4 GB wie im GE");
        let mut draft = Settings::from(&config);
        draft.texture_budget_mb = 10;
        draft.write_to(&mut config);
        assert_eq!(config.streaming_budget(), Some(512 << 20));
        draft.texture_streaming = false;
        draft.write_to(&mut config);
        assert_eq!(config.streaming_budget(), None);
    }

    #[test]
    fn on_screen_control_filters_keys_and_a_click_shows_their_actions() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Keyboard shortcuts");
        click(&ctx, &mut window, "Show keyboard");
        assert!(window.keyboard.visible);
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let control = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Ctrl" => {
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
        assert!(visible_text(&output, "Save as").is_some());
        assert!(visible_text(&output, "Next assignment").is_some());
        click(&ctx, &mut window, "English (US) · QWERTY");
        click(&ctx, &mut window, "F10");
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let _ = text_position(&output, "Free in this view");
    }

    #[test]
    fn keyboard_stays_in_place_while_jumping_between_distant_bindings() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        config.theme().apply(&ctx);
        let mut window = SettingsWindow::new(&config);
        click(&ctx, &mut window, "Keyboard shortcuts");
        click(&ctx, &mut window, "Show keyboard");
        frame(&ctx, &mut window, Vec::new());
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        let escape = visible_text(&output, "Esc").expect("Esc-Taste");
        assert!(visible_text(&output, "Cancel transformation").is_none());
        click_at(&ctx, &mut window, escape);
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        assert_eq!(visible_text(&output, "Esc"), Some(escape));
        assert!(visible_text(&output, "Cancel transformation").is_some());
        assert!(visible_text(&output, "Next assignment").is_some());

        click(&ctx, &mut window, "Next assignment");
        let (output, _) = frame(&ctx, &mut window, Vec::new());
        assert_eq!(visible_text(&output, "Esc"), Some(escape));
        assert!(visible_text(&output, "Cancel drawing").is_some());
    }
}
