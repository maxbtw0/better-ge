//! Bausteine des Einstellungsdialogs: Karten, Zeilen, Umschalter, Theme-Kacheln.

use eframe::egui::{self, Color32, CornerRadius, RichText, Sense, Stroke};
use egui_phosphor::regular as icons;

use crate::theme::{Rgb, Theme};

/// Breite der rechten Spalte mit dem Bedienelement einer Zeile.
const CONTROL_WIDTH: f32 = 260.0;

/// Abgesetzte Gruppe mit Überschrift.
pub(super) fn card(ui: &mut egui::Ui, theme: &Theme, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(title).strong().size(theme.font_size + 1.5).color(theme.text_strong.c()));
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(theme.bg_card.c())
        .stroke(Stroke::new(1.0, theme.border.c()))
        .corner_radius(theme.control_radius() + 4)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(18.0);
}

pub(super) fn row_separator(ui: &mut egui::Ui, theme: &Theme) {
    ui.add_space(4.0);
    let y = ui.next_widget_position().y;
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme.border.c().gamma_multiply(0.7)));
    ui.add_space(5.0);
}

/// Titel und Beschreibung links, ein Bedienelement rechts.
pub(super) fn row(ui: &mut egui::Ui, theme: &Theme, title: &str, description: &str, add: impl FnOnce(&mut egui::Ui) -> egui::Response) {
    settings_row(ui, theme, title, description, CONTROL_WIDTH, add);
}

fn settings_row(ui: &mut egui::Ui, theme: &Theme, title: &str, description: &str, control_width: f32, add: impl FnOnce(&mut egui::Ui) -> egui::Response) {
    let text_width = ui.available_width() - control_width - 12.0;
    let label = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let label = ui.label(RichText::new(title).color(theme.text_strong.c()));
        if !description.is_empty() {
            ui.label(RichText::new(description).small().color(theme.text_weak.c()));
        }
        label
    };
    if text_width < 120.0 {
        let label = ui.vertical(label).inner;
        ui.add_space(4.0);
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            add(ui).labelled_by(label.id)
        });
        return;
    }

    ui.horizontal(|ui| {
        let label = ui
            .allocate_ui_with_layout(egui::vec2(text_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(text_width);
                label(ui)
            })
            .inner;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| add(ui).labelled_by(label.id));
    });
}

/// Ganze Zeile klickbar, rechts ein Schalter.
pub(super) fn toggle_row(ui: &mut egui::Ui, theme: &Theme, value: &mut bool, title: &str, description: &str) -> egui::Response {
    let background = ui.painter().add(egui::Shape::Noop);
    let inner = ui.horizontal(|ui| {
        let switch = egui::vec2(36.0, 20.0);
        let text_width = (ui.available_width() - switch.x - 16.0).max(80.0);
        ui.allocate_ui_with_layout(egui::vec2(text_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(text_width);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).color(theme.text_strong.c()));
            if !description.is_empty() {
                ui.label(RichText::new(description).small().color(theme.text_weak.c()));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.allocate_exact_size(switch, Sense::hover()).0).inner
    });
    let switch = inner.inner;
    let rect = inner.response.rect.expand2(egui::vec2(6.0, 3.0));
    let mut response = ui.interact(rect, ui.id().with(("toggle-row", title)), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, title));
    if response.hovered() || response.has_focus() {
        ui.painter().set(background, egui::Shape::rect_filled(rect, theme.control_radius(), theme.widget_hover.c().gamma_multiply(if theme.is_dark() { 0.45 } else { 0.6 })));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, theme.control_radius(), Stroke::new(1.0, theme.accent.c()), egui::StrokeKind::Inside);
    }
    paint_switch(ui, theme, switch, *value, response.id);
    response
}

fn paint_switch(ui: &egui::Ui, theme: &Theme, rect: egui::Rect, on: bool, id: egui::Id) {
    let t = ui.ctx().animate_bool_responsive(id, on);
    let off_fill = if theme.is_dark() { theme.widget_active.c() } else { theme.widget_active.c() };
    let fill = off_fill.lerp_to_gamma(theme.accent.c(), t);
    let radius = rect.height() / 2.0;
    ui.painter().rect_filled(rect, radius, fill);
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), t);
    let knob = if on { theme.on_accent() } else if theme.is_dark() { theme.text.c() } else { Color32::WHITE };
    ui.painter().circle_filled(egui::pos2(knob_x, rect.center().y), radius - 3.0, knob);
}

/// Hinweis unter einer Zeile (Symbol + schwacher Text).
pub(super) fn hint(ui: &mut egui::Ui, theme: &Theme, icon: &str, text: &str) {
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(icon).color(theme.accent_text()));
        ui.label(RichText::new(text).color(theme.text.c()));
    });
}

/// Hervorgehobener Hinweis, der nicht übersehen werden soll.
pub(super) fn callout(ui: &mut egui::Ui, theme: &Theme, icon: &str, text: &str) {
    let fill = theme.selection_fill(theme.bg_card).gamma_multiply(0.7);
    colored_callout(ui, theme, icon, text, fill, theme.accent.c(), theme.accent_text());
}

/// Sicherheitshinweis in der Warnfarbe.
pub(super) fn warning(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    let color = theme.warn.c();
    colored_callout(ui, theme, icons::WARNING, text, theme.bg_card.c().lerp_to_gamma(color, 0.12), color, color);
}

fn colored_callout(ui: &mut egui::Ui, theme: &Theme, icon: &str, text: &str, fill: Color32, border: Color32, icon_color: Color32) {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border.gamma_multiply(0.55)))
        .corner_radius(theme.control_radius())
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon).size(theme.font_size + 2.0).color(icon_color));
                ui.label(RichText::new(text).color(theme.text_strong.c()));
            });
        });
}

/// Eintrag der Seitenleiste.
pub(super) fn nav_item(ui: &mut egui::Ui, theme: &Theme, selected: bool, icon: &str, label: &str) -> egui::Response {
    let fs = theme.font_size;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), fs + 20.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, theme.control_radius(), theme.selection_fill(theme.bg_tabbar));
        let bar = egui::Rect::from_min_size(rect.left_top() + egui::vec2(0.0, 7.0), egui::vec2(3.0, rect.height() - 14.0));
        painter.rect_filled(bar, 2.0, theme.accent.c());
    } else if response.hovered() {
        painter.rect_filled(rect, theme.control_radius(), theme.widget_hover.c().gamma_multiply(0.6));
    }
    if response.has_focus() {
        painter.rect_stroke(rect, theme.control_radius(), Stroke::new(1.0, theme.accent.c()), egui::StrokeKind::Inside);
    }
    let icon_color = if selected { theme.accent_text() } else { theme.text_weak.c() };
    let text_color = if selected { theme.text_strong.c() } else { theme.text.c() };
    let x = rect.left() + 14.0;
    painter.text(egui::pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(fs + 4.0), icon_color);
    let font = egui::FontId::proportional(fs + 0.5);
    let galley = painter.layout_no_wrap(label.to_owned(), font, text_color);
    let pos = egui::pos2(x + fs + 14.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(pos, galley, text_color);
    response
}

/// Einstellungszeile mit einer kompakten Auswahlgruppe.
pub(super) fn segmented_row<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    description: &str,
    value: &mut T,
    options: &[(T, &str)],
) {
    const GAP: f32 = 2.0;
    const BUTTON_PADDING_X: f32 = 6.0;
    let frame = egui::Frame::new()
        .fill(theme.bg_input.c())
        .stroke(Stroke::new(1.0, theme.border.c()))
        .corner_radius(theme.control_radius() + 2)
        .inner_margin(egui::Margin::same(2));
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widths: Vec<_> = options.iter().map(|(_, label)| {
        let text = ui.painter().layout_no_wrap((*label).to_owned(), font.clone(), theme.text.c());
        (text.size().x + 2.0 * BUTTON_PADDING_X).ceil().max(44.0)
    }).collect();
    let margin = frame.total_margin().sum();
    let width = widths.iter().sum::<f32>() + GAP * options.len().saturating_sub(1) as f32 + margin.x;
    let height = ui.spacing().interact_size.y;

    settings_row(ui, theme, title, description, width, |ui| {
        let layout = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(width > ui.available_width());
        let size = egui::vec2(width.min(ui.available_width()), height + margin.y);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::splat(GAP);
                ui.spacing_mut().button_padding.x = BUTTON_PADDING_X;
                let max_width = ui.available_width();
                options.iter().zip(widths).map(|(&(option, label), width)| {
                    let selected = *value == option;
                    let text = RichText::new(label).color(if selected { theme.on_accent() } else { theme.text.c() });
                    let mut button = egui::Button::new(text)
                        .min_size(egui::vec2(width.min(max_width), height))
                        .truncate()
                        .frame_when_inactive(selected);
                    if selected {
                        button = button.fill(theme.accent.c());
                    }
                    let response = ui.add(button);
                    if response.clicked() {
                        *value = option;
                    }
                    response
                }).reduce(|a, b| a | b).expect("mindestens eine Option")
            }).inner
        }).inner
    });
}

/// Farbfeld für eine vorgegebene Akzentfarbe.
pub(super) fn swatch(ui: &mut egui::Ui, theme: &Theme, color: Rgb, selected: bool) -> egui::Response {
    let size = 28.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, t!("Accent color")));
    let painter = ui.painter();
    let center = rect.center();
    if selected || response.hovered() {
        let ring = if selected { theme.text_strong.c() } else { theme.text_weak.c() };
        painter.circle_stroke(center, size / 2.0, Stroke::new(2.0, ring));
    }
    painter.circle_filled(center, size / 2.0 - 4.0, color.c());
    if selected {
        let check = if color.luma() > 0.6 { Color32::from_rgb(0x10, 0x12, 0x16) } else { Color32::WHITE };
        painter.text(center, egui::Align2::CENTER_CENTER, icons::CHECK, egui::FontId::proportional(13.0), check);
    }
    response
}

/// Klickbare Vorschau eines Themes als verkleinerte Editor-Oberfläche.
pub(super) fn theme_tile(ui: &mut egui::Ui, theme: &Theme, preview: Theme, selected: bool, width: f32) -> egui::Response {
    let fs = theme.font_size;
    let preview_height = (width * 0.58).clamp(60.0, 150.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, preview_height + 2.0 * fs + 18.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, preview.kind.label()));
    let painter = ui.painter();
    let outer_radius = theme.control_radius() + 4;
    let frame = egui::Rect::from_min_size(rect.min, egui::vec2(width, preview_height));
    painter.rect_filled(frame, outer_radius, preview.bg_app.c());

    // Verkleinerte Oberfläche: Menüleiste, Seitenpanel mit Auswahl, Hauptpanel mit Text und Hauptaktion.
    let p = frame.shrink(6.0);
    let r = CornerRadius::same(3);
    let bar = egui::Rect::from_min_size(p.min, egui::vec2(p.width(), p.height() * 0.13));
    painter.rect_filled(bar, r, preview.bg_tabbar.c());
    for i in 0..3 {
        painter.circle_filled(bar.left_center() + egui::vec2(7.0 + i as f32 * 8.0, 0.0), 2.2, preview.text_weak.c());
    }
    let below = bar.bottom() + 4.0;
    let side = egui::Rect::from_min_max(egui::pos2(p.left(), below), egui::pos2(p.left() + p.width() * 0.32, p.bottom()));
    painter.rect_filled(side, r, preview.bg_panel.c());
    let line_h = (side.height() / 9.0).clamp(3.0, 6.0);
    for i in 0..5 {
        let y = side.top() + 6.0 + i as f32 * (line_h + 5.0);
        if y + line_h > side.bottom() - 4.0 {
            break;
        }
        let row = egui::Rect::from_min_size(egui::pos2(side.left() + 5.0, y), egui::vec2(side.width() * if i % 2 == 0 { 0.7 } else { 0.55 }, line_h));
        if i == 1 {
            let sel = egui::Rect::from_min_max(egui::pos2(side.left() + 2.0, y - 2.0), egui::pos2(side.right() - 2.0, y + line_h + 2.0));
            painter.rect_filled(sel, r, preview.selection_fill(preview.bg_panel));
            painter.rect_filled(egui::Rect::from_min_size(sel.min, egui::vec2(2.0, sel.height())), 1.0, preview.accent.c());
            painter.rect_filled(row, 2.0, preview.text_strong.c());
        } else {
            painter.rect_filled(row, 2.0, preview.text_weak.c().gamma_multiply(0.8));
        }
    }
    let main = egui::Rect::from_min_max(egui::pos2(side.right() + 4.0, below), p.max);
    painter.rect_filled(main, r, preview.bg_panel.c());
    let title = egui::Rect::from_min_size(main.min + egui::vec2(7.0, 7.0), egui::vec2(main.width() * 0.45, line_h + 1.0));
    painter.rect_filled(title, 2.0, preview.text_strong.c());
    for (i, w) in [0.75, 0.6].into_iter().enumerate() {
        let y = title.bottom() + 6.0 + i as f32 * (line_h + 4.0);
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(main.left() + 7.0, y), egui::vec2(main.width() * w, line_h - 1.0)), 2.0, preview.text_weak.c().gamma_multiply(0.8));
    }
    let button = egui::Rect::from_min_size(main.right_bottom() - egui::vec2(main.width() * 0.34 + 7.0, line_h * 2.6 + 7.0), egui::vec2(main.width() * 0.34, line_h * 2.6));
    painter.rect_filled(button, 3.0, preview.accent.c());
    let input = egui::Rect::from_min_size(egui::pos2(main.left() + 7.0, button.top()), egui::vec2(main.width() * 0.4, button.height()));
    painter.rect_filled(input, 3.0, preview.widget.c());

    let outline = if selected {
        Stroke::new(2.0, theme.accent.c())
    } else if response.hovered() {
        Stroke::new(1.0, theme.text_weak.c())
    } else {
        Stroke::new(1.0, theme.border.c())
    };
    painter.rect_stroke(frame, outer_radius, outline, egui::StrokeKind::Outside);
    if response.has_focus() {
        painter.rect_stroke(frame.expand(3.0), outer_radius + 2, Stroke::new(1.0, theme.accent.c()), egui::StrokeKind::Outside);
    }

    let text_top = frame.bottom() + 8.0;
    let mut x = rect.left() + 2.0;
    if selected {
        painter.text(egui::pos2(x, text_top), egui::Align2::LEFT_TOP, icons::CHECK_CIRCLE, egui::FontId::proportional(fs + 2.0), theme.accent_text());
        x += fs + 6.0;
    }
    let name = painter.layout_no_wrap(preview.kind.label().to_owned(), egui::FontId::proportional(fs + 1.0), theme.text_strong.c());
    painter.galley(egui::pos2(x, text_top), name, theme.text_strong.c());
    painter.text(
        egui::pos2(rect.left() + 2.0, text_top + fs + 5.0),
        egui::Align2::LEFT_TOP,
        preview.kind.description(),
        egui::FontId::proportional(fs - 1.5),
        theme.text_weak.c(),
    );
    response
}
