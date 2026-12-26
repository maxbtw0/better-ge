//! Gemeinsamer Fensterrahmen für Editor-Dialoge.
use crate::panels::widgets::FOOTER_BUTTON;
use crate::theme::Theme;
use crate::window_drag::drag_window;
use eframe::egui;
use egui_phosphor::regular as icons;

/// Fußleiste eines Dialogs.
pub fn bar(theme: &Theme) -> egui::Frame {
    egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(14, 10))
}

const TITLE_HEIGHT: f32 = 38.0;
/// Platz des X am rechten Rand der Titelleiste.
const TITLE_CLOSE: f32 = 40.0;

/// Titelleiste mit X; liefert ihre Fläche und ob das X geklickt wurde.
fn title_row(ui: &mut egui::Ui, width: f32, title: &str, indent: f32, theme: &Theme) -> (egui::Rect, bool) {
    let (bar, _) = ui.allocate_exact_size(egui::vec2(width, TITLE_HEIGHT), egui::Sense::hover());
    ui.painter().text(
        egui::pos2(bar.left() + indent, bar.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(theme.font_size + 2.0),
        theme.text_strong.c(),
    );
    let x = egui::Rect::from_center_size(egui::pos2(bar.right() - 22.0, bar.center().y), egui::vec2(26.0, 24.0));
    let close = ui.put(x, egui::Button::new(icons::X).frame(false)).on_hover_text(t!("Close")).clicked();
    ui.painter().hline(bar.x_range(), bar.bottom(), egui::Stroke::new(1.0, theme.border.c()));
    (bar, close)
}

pub enum Kind {
    Modal { dim: bool },
    Floating,
}

/// Verschiebbarer Dialog mit Titelleiste. Liefert den Inhalt und ob er über X
/// oder Escape geschlossen werden soll (ein Klick daneben schließt nicht).
#[allow(clippy::too_many_arguments)]
pub fn dialog<R: Default>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    size: egui::Vec2,
    pos: &mut Option<egui::Pos2>,
    kind: Kind,
    theme: &Theme,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    let id = egui::Id::new(id);
    let screen = ctx.content_rect();
    let size = size.min(screen.size() - egui::vec2(24.0, 24.0)).max(egui::vec2(320.0, 240.0));
    let title_bar = id.with("title-bar");
    let floating = matches!(kind, Kind::Floating);
    let actual_size = if floating {
        ctx.memory(|m| m.area_rect(id)).map_or(size, |rect| rect.size())
    } else {
        size
    };
    drag_window(ctx, title_bar, id, actual_size, pos);
    let frame = egui::Frame::window(&ctx.global_style())
        .inner_margin(egui::Margin::ZERO)
        .fill(theme.bg_panel.c());
    let draw = |ui: &mut egui::Ui| {
        let size = if floating { ui.available_size() } else { size };
        ui.set_min_size(size);
        ui.set_max_size(size);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.style_mut().interaction.selectable_labels = false;
        let (bar, close) = title_row(ui, size.x, title, 14.0, theme);
        ui.interact(bar.with_max_x(bar.right() - TITLE_CLOSE), title_bar, egui::Sense::drag());
        let body = egui::Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() + 1.0), bar.min + size);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        inner.set_clip_rect(body.intersect(ui.clip_rect()));
        let r = content(&mut inner);
        ui.allocate_rect(body, egui::Sense::hover());
        (r, close)
    };
    let ((r, close), can_escape) = match kind {
        Kind::Modal { dim } => {
            let mut area = egui::Modal::default_area(id);
            if let Some(p) = pos {
                area = egui::Area::new(id)
                    .kind(egui::UiKind::Modal)
                    .order(egui::Order::Foreground)
                    .sense(egui::Sense::hover())
                    .constrain(false)
                    .current_pos(*p);
            }
            let backdrop = if dim {
                egui::Color32::from_black_alpha(100)
            } else {
                egui::Color32::TRANSPARENT
            };
            let modal = egui::Modal::new(id).area(area).frame(frame).backdrop_color(backdrop).show(ctx, draw);
            (modal.inner, modal.is_top_modal && !modal.any_popup_open)
        }
        Kind::Floating => {
            // Der Szenenbaum bleibt für die Auswahl von Suchobjekt und Vorlage erreichbar.
            let mut window = egui::Window::new(title)
                .id(id)
                .title_bar(false)
                .collapsible(false)
                .frame(frame)
                .default_pos(screen.center() - size * 0.5)
                .default_size(size)
                .min_size(egui::vec2(340.0, 220.0))
                .resizable(true);
            // Nur beim Ziehen vorgeben, sonst bestimmt egui die Position beim Skalieren am linken/oberen Rand.
            if let Some(origin) = pos.take() {
                window = window.current_pos(origin);
            }
            let result = window.show(ctx, draw).and_then(|response| response.inner).unwrap_or_default();
            (result, !egui::Popup::is_any_open(ctx) && !ctx.egui_wants_keyboard_input())
        }
    };
    let esc = can_escape && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    (r, close || esc)
}

/// Kurzer modaler Dialog (Frage, Meldung, einzelne Eingabe): Die Höhe folgt dem Inhalt, `footer` bekommt eine Zeile von
/// rechts nach links (Hauptaktion zuerst). Liefert das Ergebnis der Fußleiste und ob X oder Escape gedrückt wurde.
pub fn prompt<R>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    width: f32,
    theme: &Theme,
    body: impl FnOnce(&mut egui::Ui),
    footer: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    let id = egui::Id::new(id);
    let title_bar = id.with("title-bar");
    // Gezogene Position gilt, solange der Dialog offen ist; der nächste erscheint wieder in der Mitte.
    let pass = ctx.cumulative_pass_nr();
    let mut pos = ctx.data(|d| d.get_temp::<(Option<egui::Pos2>, u64)>(id)).filter(|(_, last)| pass <= last + 1).and_then(|(pos, _)| pos);
    let shown = ctx.memory(|m| m.area_rect(id)).map_or(egui::vec2(width, 160.0), |r| r.size());
    drag_window(ctx, title_bar, id, shown, &mut pos);
    ctx.data_mut(|d| d.insert_temp(id, (pos, pass)));
    let mut area = egui::Modal::default_area(id);
    if let Some(p) = pos {
        area = egui::Area::new(id).kind(egui::UiKind::Modal).order(egui::Order::Foreground).sense(egui::Sense::hover()).constrain(false).current_pos(p);
    }
    let modal = egui::Modal::new(id).area(area).frame(frame(ctx, theme)).backdrop_color(egui::Color32::from_black_alpha(100)).show(ctx, |ui| {
        let width = window_width(ctx, width);
        let (bar, close) = compact(ui, width, title, 14.0, theme, body);
        ui.interact(bar.with_max_x(bar.right() - TITLE_CLOSE), title_bar, egui::Sense::drag());
        (footer_row(ui, theme, footer), close)
    });
    let can_escape = modal.is_top_modal && !modal.any_popup_open;
    let esc = can_escape && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let (result, close) = modal.inner;
    (result, close || esc)
}

/// Kleines schwebendes Fenster ohne Eingaben (Hilfe, abgetrennte Menüs), Höhe nach Inhalt. `false` nach dem Schließen.
/// `collapsible` ergänzt den Pfeil zum Einklappen.
pub fn info_window(ctx: &egui::Context, id: egui::Id, title: &str, width: f32, collapsible: bool, theme: &Theme, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let collapsed_id = id.with("collapsed");
    let collapsed = collapsible && ctx.data(|d| d.get_temp(collapsed_id).unwrap_or(false));
    let width = window_width(ctx, width);
    let default = ctx.content_rect().center() - egui::vec2(width * 0.5, 240.0);
    let window = egui::Window::new(title).id(id).title_bar(false).auto_sized().frame(frame(ctx, theme)).default_pos(default);
    let close = window.show(ctx, |ui| {
        if collapsed {
            ui.set_width(width);
        }
        let indent = if collapsible { 34.0 } else { 14.0 };
        let (bar, close) = if collapsed { title_row(ui, width, title, indent, theme) } else { compact(ui, width, title, indent, theme, body) };
        if collapsible {
            let rect = egui::Rect::from_center_size(egui::pos2(bar.left() + 19.0, bar.center().y), egui::vec2(24.0, 24.0));
            let icon = if collapsed { icons::CARET_RIGHT } else { icons::CARET_DOWN };
            let hint = if collapsed { t!("Expand") } else { t!("Collapse") };
            if ui.put(rect, egui::Button::new(icon).frame(false)).on_hover_text(hint).clicked() {
                ctx.data_mut(|d| d.insert_temp(collapsed_id, !collapsed));
            }
        }
        close
    });
    !close.and_then(|r| r.inner).unwrap_or(false)
}

fn window_width(ctx: &egui::Context, width: f32) -> f32 {
    width.min(ctx.content_rect().width() - 24.0).max(200.0)
}

fn frame(ctx: &egui::Context, theme: &Theme) -> egui::Frame {
    egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::ZERO).fill(theme.bg_panel.c())
}

/// Titelleiste und Inhalt mit Rand; liefert die Titelleiste und ob das X geklickt wurde.
fn compact(ui: &mut egui::Ui, width: f32, title: &str, indent: f32, theme: &Theme, body: impl FnOnce(&mut egui::Ui)) -> (egui::Rect, bool) {
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.style_mut().interaction.selectable_labels = false;
    let bar = title_row(ui, width, title, indent, theme);
    egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        body(ui);
    });
    bar
}

fn footer_row<R>(ui: &mut egui::Ui, theme: &Theme, footer: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let radius = ui.visuals().window_corner_radius;
    let frame = bar(theme).corner_radius(egui::CornerRadius { nw: 0, ne: 0, ..radius });
    frame
        .show(ui, |ui| {
            let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), footer).inner
        })
        .inner
}

/// Button einer Fußleiste in einheitlicher Mindestbreite.
pub fn button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(egui::Button::new(text).min_size(egui::vec2(FOOTER_BUTTON, 0.0))).clicked()
}

/// Hauptaktion eines Dialogs. Sie hat den Fokus, solange nichts anderes ihn hat: Enter löst sie aus.
pub fn primary(ui: &mut egui::Ui, theme: &Theme, enabled: bool, text: &str) -> bool {
    let r = ui.add_enabled(enabled, theme.primary_button(text).min_size(egui::vec2(FOOTER_BUTTON, 0.0)));
    if enabled && ui.memory(|m| m.focused()).is_none() {
        r.request_focus();
    }
    r.clicked()
}

/// Symbol links, daneben die Kernaussage und die Erklärung.
pub fn message(ui: &mut egui::Ui, icon: &str, color: egui::Color32, headline: &str, theme: &Theme, details: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.label(egui::RichText::new(icon).size(theme.font_size + 15.0).color(color));
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add_space(4.0);
            if !headline.is_empty() {
                ui.label(egui::RichText::new(headline).strong().color(theme.text_strong.c()));
            }
            details(ui);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zeichnet den Dialog, bis er steht, drückt dann `key`: (Hauptaktion, Nebenaktion, geschlossen).
    fn press(key: egui::Key) -> (bool, bool, bool) {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let mut result = (false, false, false);
        for frame in 0..5 {
            let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
                events: if frame == 3 { vec![event(true), event(false)] } else { Vec::new() },
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let ((main, other), close) = prompt(ui.ctx(), "test", "Test", 400.0, &theme, |ui| _ = ui.label("Text"), |ui| {
                    let main = primary(ui, &theme, true, "Save");
                    (main, button(ui, "Discard"))
                });
                assert!(frame >= 3 || !(main || other || close), "löst ohne Eingabe aus");
                result = (result.0 | main, result.1 | other, result.2 | close);
            });
        }
        result
    }

    #[test]
    fn enter_runs_the_main_action_and_escape_only_closes() {
        assert_eq!(press(egui::Key::Enter), (true, false, false));
        assert_eq!(press(egui::Key::Escape), (false, false, true));
    }
}
