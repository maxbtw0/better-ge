//! Zeichnet die Fenster der Python-Skripte (`ge.Window`, Modell in `scripting::ui`) und meldet Klicks und
//! Änderungen zurück.

use std::collections::HashMap;

use eframe::egui::{self, vec2, ComboBox, DragValue, RichText, ScrollArea, TextEdit};
use scripting::ui::{UiEvent, Widget, WidgetKind};

use crate::dialog::{bar, dialog, Kind};
use crate::theme::Theme;

/// Positionen beim Ziehen (pro Fenstertitel, damit ein neu gebautes Fenster an seinem Platz bleibt).
pub type Positions = HashMap<String, Option<egui::Pos2>>;

/// Alle Skriptfenster für diesen Frame im Stil der Editor-Dialoge; liefert die Ereignisse
/// (Callbacks laufen danach, ohne Lock).
pub fn show(ctx: &egui::Context, theme: &Theme, positions: &mut Positions) -> Vec<UiEvent> {
    let mut events = Vec::new();
    if !scripting::ui::has_windows() {
        return events;
    }
    scripting::ui::with_windows(|windows| {
        for w in windows.iter_mut() {
            let id = w.id;
            let size = vec2(w.width.unwrap_or(520.0), w.height.unwrap_or(400.0));
            let pos = positions.entry(w.title.clone()).or_default();
            let widgets = &mut w.widgets;
            let root = widgets[0].children.clone();
            let footer = root.iter().copied().find(|&c| widgets[c].kind == WidgetKind::Footer);
            let ((), close) = dialog(ctx, &format!("script-window:{}", w.title), &w.title, size, pos, Kind::Floating, theme, |ui| {
                if let Some(f) = footer {
                    egui::Panel::bottom(egui::Id::new(("script-footer", id))).frame(bar(theme)).show(ui, |ui| {
                        draw_footer(ui, id, theme, widgets, f, &mut events);
                    });
                }
                egui::Frame::new().inner_margin(10).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for &c in root.iter().filter(|&&c| Some(c) != footer) {
                        draw(ui, id, theme, widgets, c, &mut events);
                    }
                });
            });
            if close {
                events.push(UiEvent::Closed { window: id });
            }
        }
    });
    events
}

/// Fußleiste: Nicht-Buttons links, Buttons rechtsbündig in der angelegten Reihenfolge.
fn draw_footer(ui: &mut egui::Ui, window: u64, theme: &Theme, widgets: &mut [Widget], i: usize, events: &mut Vec<UiEvent>) {
    let (buttons, others): (Vec<usize>, Vec<usize>) =
        widgets[i].children.iter().partition(|&&c| matches!(widgets[c].kind, WidgetKind::Button { .. }));
    ui.add_enabled_ui(widgets[i].enabled, |ui| {
        ui.horizontal(|ui| {
            for &c in &others {
                draw(ui, window, theme, widgets, c, events);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for &c in buttons.iter().rev() {
                    draw(ui, window, theme, widgets, c, events);
                }
            });
        });
    });
}

fn draw(ui: &mut egui::Ui, window: u64, theme: &Theme, widgets: &mut [Widget], i: usize, events: &mut Vec<UiEvent>) {
    let enabled = widgets[i].enabled;
    let width = widgets[i].width;
    let children = widgets[i].children.clone();
    let mut container = |ui: &mut egui::Ui, widgets: &mut [Widget]| {
        if let Some(w) = width {
            ui.set_min_width(w);
        }
        for c in &children {
            draw(ui, window, theme, widgets, *c, events);
        }
    };
    match &widgets[i].kind {
        WidgetKind::Column => {
            ui.add_enabled_ui(enabled, |ui| ui.vertical(|ui| container(ui, widgets)));
            return;
        }
        WidgetKind::Row => {
            ui.add_enabled_ui(enabled, |ui| ui.horizontal(|ui| container(ui, widgets)));
            return;
        }
        WidgetKind::Group { title } => {
            let title = title.clone();
            ui.add_enabled_ui(enabled, |ui| {
                ui.group(|ui| {
                    ui.vertical(|ui| {
                        if !title.is_empty() {
                            ui.label(RichText::new(title).strong());
                        }
                        container(ui, widgets);
                    })
                })
            });
            return;
        }
        WidgetKind::Footer => {
            draw_footer(ui, window, theme, widgets, i, events);
            return;
        }
        _ => {}
    }
    let w = &mut widgets[i];
    let size = vec2(w.width.unwrap_or(0.0), w.height.unwrap_or(0.0));
    let tooltip = w.tooltip.clone();
    let mut clicked = false;
    let mut changed = false;
    let response = ui
        .add_enabled_ui(enabled, |ui| match &mut w.kind {
            WidgetKind::Label { text } => {
                let r = ui.label(text.as_str());
                if size.x > 0.0 && r.rect.width() < size.x {
                    ui.add_space(size.x - r.rect.width());
                }
                Some(r)
            }
            WidgetKind::Button { text, primary } => {
                let button = if *primary { theme.primary_button(text.as_str()) } else { egui::Button::new(text.as_str()) };
                let r = ui.add(button.min_size(size));
                clicked = r.clicked();
                Some(r)
            }
            WidgetKind::Separator => {
                ui.separator();
                None
            }
            WidgetKind::TextArea { value, read_only } => {
                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                // Ohne Höhe den restlichen Platz füllen.
                let rest = ui.available_height();
                let height = w.height.unwrap_or(if rest.is_finite() { rest.max(row * 3.0) } else { row * 8.0 });
                let width = w.width.unwrap_or_else(|| ui.available_width());
                // Wie die übrigen Eingabefelder: Eingabehintergrund mit Rahmen.
                const PAD: f32 = 6.0;
                let (inner_w, inner_h) = (width - 2.0 * PAD - 2.0, height - 2.0 * PAD - 2.0);
                let r = egui::Frame::new()
                    .fill(theme.bg_input.c())
                    .stroke(egui::Stroke::new(1.0, theme.border.c()))
                    .corner_radius(theme.control_radius())
                    .inner_margin(PAD)
                    .show(ui, |ui| {
                        ui.set_min_size(vec2(inner_w, inner_h));
                        ScrollArea::both()
                            .id_salt(("script-text", window, i))
                            .auto_shrink(false)
                            .max_height(inner_h)
                            .max_width(inner_w)
                            .show(ui, |ui| {
                                let rows = (inner_h / row).floor().max(1.0) as usize;
                                let edit = |t| {
                                    TextEdit::multiline(t)
                                        .font(egui::TextStyle::Monospace)
                                        .frame(egui::Frame::NONE)
                                        .desired_width(inner_w)
                                        .desired_rows(rows)
                                };
                                if *read_only {
                                    ui.add(edit(&mut value.as_str()))
                                } else {
                                    ui.add(edit(value))
                                }
                            })
                            .inner
                    })
                    .inner;
                changed = r.changed();
                Some(r)
            }
            WidgetKind::TextField { text, value } => {
                let r = ui
                    .horizontal(|ui| {
                        if !text.is_empty() {
                            ui.label(text.as_str());
                        }
                        let mut edit = TextEdit::singleline(value);
                        if let Some(w) = w.width {
                            edit = edit.desired_width(w);
                        }
                        ui.add(edit)
                    })
                    .inner;
                changed = r.changed();
                Some(r)
            }
            WidgetKind::Checkbox { text, value } => {
                let r = ui.checkbox(value, text.as_str());
                changed = r.changed();
                Some(r)
            }
            WidgetKind::Number { text, value, min, max, decimals, live } => {
                let r = ui
                    .horizontal(|ui| {
                        if !text.is_empty() {
                            ui.label(text.as_str());
                        }
                        let range = min.unwrap_or(f64::NEG_INFINITY)..=max.unwrap_or(f64::INFINITY);
                        let speed = 10f64.powi(-(*decimals as i32)).max(0.001);
                        ui.add_sized(
                            vec2(w.width.unwrap_or(70.0), ui.spacing().interact_size.y),
                            DragValue::new(value).range(range).max_decimals(*decimals).speed(speed),
                        )
                    })
                    .inner;
                if *live {
                    changed = r.changed();
                } else {
                    // Erst melden, wenn Ziehen bzw. Tippen vorbei ist.
                    let id = egui::Id::new(("script-number-pending", window, i));
                    let pending = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) || r.changed();
                    let busy = r.dragged() || r.has_focus();
                    changed = pending && !busy;
                    ui.data_mut(|d| d.insert_temp(id, pending && busy));
                }
                Some(r)
            }
            WidgetKind::Choice { text, options, selected } => {
                let before = *selected;
                let r = ui
                    .horizontal(|ui| {
                        if !text.is_empty() {
                            ui.label(text.as_str());
                        }
                        let mut combo = ComboBox::from_id_salt(("script-choice", window, i))
                            .selected_text(options.get(*selected).map_or("", String::as_str));
                        if let Some(w) = w.width {
                            combo = combo.width(w);
                        }
                        combo
                            .show_ui(ui, |ui| {
                                for (k, o) in options.iter().enumerate() {
                                    ui.selectable_value(selected, k, o.as_str());
                                }
                            })
                            .response
                    })
                    .inner;
                changed = *selected != before;
                Some(r)
            }
            WidgetKind::Column | WidgetKind::Row | WidgetKind::Group { .. } | WidgetKind::Footer => None,
        })
        .inner;
    if let (Some(r), false) = (response, tooltip.is_empty()) {
        r.on_hover_text(tooltip);
    }
    if clicked {
        events.push(UiEvent::Clicked { window, widget: i });
    }
    if changed {
        events.push(UiEvent::Changed { window, widget: i });
    }
}
