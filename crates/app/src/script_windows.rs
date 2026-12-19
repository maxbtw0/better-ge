//! Zeichnet die Fenster der Python-Skripte (`ge.Window`, Modell in `scripting::ui`) und meldet Klicks und
//! Änderungen zurück.
//!
//! Layout-Norm (siehe „Fenster-Stil“ in `CLAUDE.md`): Inhalt in einem Scrollbereich über einer festen, deckenden
//! Fußleiste. Spalten und Gruppen sind ein Formular: Beschriftungen von Zahlen-, Auswahl- und Textfeldern stehen in
//! einer gemeinsamen Spalte, die Eingaben füllen den Rest der Breite. Gruppen nehmen die volle Breite ein, Zeilen
//! teilen ihre Breite gleichmäßig auf ihre Elemente auf.

use std::collections::HashMap;

use eframe::egui::{self, vec2, ComboBox, DragValue, RichText, ScrollArea, TextEdit};
use scripting::ui::{UiEvent, Widget, WidgetKind};

use crate::dialog::{bar, dialog, Kind};
use crate::theme::Theme;

/// Positionen beim Ziehen (pro Fenstertitel, damit ein neu gebautes Fenster an seinem Platz bleibt).
pub type Positions = HashMap<String, Option<egui::Pos2>>;

/// Innenabstand des Fensterinhalts.
const PAD: i8 = 12;
/// Senkrechter Abstand zwischen Elementen.
const GAP: f32 = 6.0;
/// Waagrechter Abstand zwischen Zellen einer Zeile.
const CELL_GAP: f32 = 6.0;
/// Mindest- und Höchstbreite der Beschriftungsspalte (Höchstwert als Anteil der Breite).
const LABEL_MIN: f32 = 90.0;
const LABEL_MAX_SHARE: f32 = 0.5;
/// Mindestbreite der Buttons in der Fußleiste.
const FOOTER_BUTTON: f32 = 96.0;

/// Wie ein Element in seinem Container sitzt.
#[derive(Clone, Copy)]
enum Fit {
    /// In einer Spalte/Gruppe: Feldbeschriftungen haben die gemeinsame Breite.
    Form { label: f32 },
    /// In einer Zelle einer Zeile: Beschriftung so breit wie nötig, Eingabe/Button füllt die Zelle.
    Cell,
}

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
            let body: Vec<usize> = root.iter().copied().filter(|&c| Some(c) != footer).collect();
            // Ein Textbereich ohne Höhe füllt das Fenster selbst (kein Scrollbereich drumherum).
            let fills = body.iter().any(|&c| matches!(widgets[c].kind, WidgetKind::TextArea { .. }) && widgets[c].height.is_none());
            let ((), close) = dialog(ctx, &format!("script-window:{}", w.title), &w.title, size, pos, Kind::Floating, theme, |ui| {
                if let Some(f) = footer {
                    egui::Panel::bottom(egui::Id::new(("script-footer", id))).frame(bar(theme)).show(ui, |ui| {
                        draw_footer(ui, id, theme, widgets, f, &mut events);
                    });
                }
                // Der Inhalt bekommt nur den Platz über der Fußleiste und wird darauf beschnitten.
                let rect = ui.available_rect_before_wrap();
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                    let content = |ui: &mut egui::Ui, widgets: &mut [Widget], events: &mut Vec<UiEvent>| {
                        egui::Frame::new().inner_margin(PAD).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            // Eine Beschriftungsspalte für das ganze Fenster: Eingaben in allen Gruppen fluchten.
                            let mut widest: f32 = 0.0;
                            for &c in &body {
                                widest = widest.max(widest_label(ui, widgets, c));
                            }
                            let label = (widest + 14.0).max(LABEL_MIN).min(ui.available_width() * LABEL_MAX_SHARE);
                            column(ui, id, theme, widgets, &body, label, events);
                        });
                    };
                    if fills {
                        content(ui, widgets, &mut events);
                    } else {
                        ScrollArea::vertical()
                            .id_salt(("script-body", id))
                            .auto_shrink([false, false])
                            .show(ui, |ui| content(ui, widgets, &mut events));
                    }
                });
            });
            if close {
                events.push(UiEvent::Closed { window: id });
            }
        }
    });
    // Ziehen beendet, ohne dass der letzte Frame noch etwas geändert hat: offenen Undo-Schritt schließen.
    let value_event = events.iter().any(|e| matches!(e, UiEvent::Dragging { .. } | UiEvent::Changed { .. }));
    if scripting::ui::drag_window().is_some() && !value_event && !ctx.input(|i| i.pointer.any_down()) {
        events.push(UiEvent::DragEnd);
    }
    events
}

/// Fußleiste: Nicht-Buttons links, Buttons rechtsbündig in der angelegten Reihenfolge (einheitliche Mindestbreite).
fn draw_footer(ui: &mut egui::Ui, window: u64, theme: &Theme, widgets: &mut [Widget], i: usize, events: &mut Vec<UiEvent>) {
    let (buttons, others): (Vec<usize>, Vec<usize>) =
        widgets[i].children.iter().partition(|&&c| matches!(widgets[c].kind, WidgetKind::Button { .. }));
    for &b in &buttons {
        let w = &mut widgets[b];
        w.width = Some(w.width.unwrap_or(0.0).max(FOOTER_BUTTON));
    }
    ui.add_enabled_ui(widgets[i].enabled, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for &c in &others {
                draw(ui, window, theme, widgets, c, Fit::Cell, events);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for &c in buttons.iter().rev() {
                    draw(ui, window, theme, widgets, c, Fit::Form { label: 0.0 }, events);
                }
            });
        });
    });
}

/// Beschriftung eines Felds (Zahl, Auswahl, Textfeld), die in der Beschriftungsspalte steht.
fn field_label(kind: &WidgetKind) -> Option<&str> {
    match kind {
        WidgetKind::Number { text, .. } | WidgetKind::Choice { text, .. } | WidgetKind::TextField { text, .. } if !text.is_empty() => {
            Some(text)
        }
        _ => None,
    }
}

fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    egui::WidgetText::from(text)
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
        .size()
        .x
}

/// Breiteste Feldbeschriftung in Spalten/Gruppen unterhalb von `i` (Zeilen haben eigene, natürliche Beschriftungen).
fn widest_label(ui: &egui::Ui, widgets: &[Widget], i: usize) -> f32 {
    match &widgets[i].kind {
        WidgetKind::Column | WidgetKind::Group { .. } => {
            widgets[i].children.iter().map(|&c| widest_label(ui, widgets, c)).fold(0.0, f32::max)
        }
        kind => field_label(kind).map_or(0.0, |t| text_width(ui, t)),
    }
}

/// Elemente untereinander als Formular (Beschriftungsspalte der Breite `label`).
fn column(ui: &mut egui::Ui, window: u64, theme: &Theme, widgets: &mut [Widget], children: &[usize], label: f32, events: &mut Vec<UiEvent>) {
    ui.spacing_mut().item_spacing.y = GAP;
    for &c in children {
        draw(ui, window, theme, widgets, c, Fit::Form { label }, events);
    }
}

/// Elemente nebeneinander; Elemente ohne eigene Breite teilen sich den Rest gleichmäßig.
fn row(ui: &mut egui::Ui, window: u64, theme: &Theme, widgets: &mut [Widget], children: &[usize], events: &mut Vec<UiEvent>) {
    if children.is_empty() {
        return;
    }
    let avail = ui.available_width();
    let fixed: f32 = children.iter().filter_map(|&c| widgets[c].width).sum();
    let flexible = children.iter().filter(|&&c| widgets[c].width.is_none()).count().max(1) as f32;
    let cell = ((avail - fixed - CELL_GAP * (children.len() - 1) as f32) / flexible).max(30.0);
    let height = ui.spacing().interact_size.y;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = CELL_GAP;
        for &c in children {
            let w = widgets[c].width.unwrap_or(cell);
            ui.allocate_ui_with_layout(vec2(w, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(w);
                draw(ui, window, theme, widgets, c, Fit::Cell, events);
            });
        }
    });
}

fn draw(ui: &mut egui::Ui, window: u64, theme: &Theme, widgets: &mut [Widget], i: usize, fit: Fit, events: &mut Vec<UiEvent>) {
    let enabled = widgets[i].enabled;
    let children = widgets[i].children.clone();
    match &widgets[i].kind {
        WidgetKind::Column => {
            let label = match fit {
                Fit::Form { label } => label,
                Fit::Cell => LABEL_MIN,
            };
            ui.add_enabled_ui(enabled, |ui| ui.vertical(|ui| column(ui, window, theme, widgets, &children, label, events)));
            return;
        }
        WidgetKind::Row => {
            ui.add_enabled_ui(enabled, |ui| row(ui, window, theme, widgets, &children, events));
            return;
        }
        WidgetKind::Group { title } => {
            let title = title.clone();
            let label = match fit {
                Fit::Form { label } => label,
                Fit::Cell => LABEL_MIN,
            };
            ui.add_enabled_ui(enabled, |ui| {
                egui::Frame::new()
                    .fill(theme.bg_input.c().gamma_multiply(0.35))
                    .stroke(egui::Stroke::new(1.0, theme.border.c()))
                    .corner_radius(theme.control_radius())
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = GAP;
                            if !title.is_empty() {
                                ui.label(RichText::new(title).strong());
                            }
                            column(ui, window, theme, widgets, &children, label, events);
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
    let height = ui.spacing().interact_size.y;
    let tooltip = w.tooltip.clone();
    let explicit = w.width;
    let mut clicked = false;
    let mut changed = false;
    let mut dragging = false;
    // Feld: Beschriftung (Spalte bzw. natürliche Breite), danach die Eingabe in der restlichen Breite.
    let field = |ui: &mut egui::Ui, text: &str, add: &mut dyn FnMut(&mut egui::Ui, f32) -> egui::Response| -> egui::Response {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = CELL_GAP;
            if !text.is_empty() {
                match fit {
                    Fit::Form { label } => {
                        let layout = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(vec2(label - CELL_GAP, height), layout, |ui| {
                            ui.set_width(label - CELL_GAP);
                            ui.add(egui::Label::new(text).truncate());
                        });
                    }
                    Fit::Cell => {
                        ui.label(text);
                    }
                }
            }
            let width = explicit.unwrap_or_else(|| ui.available_width()).max(30.0);
            add(ui, width)
        })
        .inner
    };
    let response = ui
        .add_enabled_ui(enabled, |ui| match &mut w.kind {
            WidgetKind::Label { text } => Some(match fit {
                Fit::Cell => ui.add(egui::Label::new(text.as_str()).truncate()),
                Fit::Form { .. } => ui.label(text.as_str()),
            }),
            WidgetKind::Button { text, primary } => {
                let button = if *primary { theme.primary_button(text.as_str()) } else { egui::Button::new(text.as_str()) };
                let width = match fit {
                    Fit::Cell => explicit.unwrap_or_else(|| ui.available_width()),
                    Fit::Form { .. } => explicit.unwrap_or(0.0),
                };
                let r = ui.add(button.min_size(vec2(width, height)));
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
                let width = explicit.unwrap_or_else(|| ui.available_width());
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
                let r = field(ui, text, &mut |ui, width| ui.add(TextEdit::singleline(value).desired_width(width)));
                changed = r.changed();
                Some(r)
            }
            WidgetKind::Checkbox { text, value } => {
                let r = ui.checkbox(value, text.as_str());
                changed = r.changed();
                Some(r)
            }
            WidgetKind::Number { text, value, min, max, decimals, live } => {
                let range = min.unwrap_or(f64::NEG_INFINITY)..=max.unwrap_or(f64::INFINITY);
                // Ziehgeschwindigkeit pro Pixel: ganze Zahlen 1 pro 5 px, sonst mindestens 0,01.
                let speed = if *decimals == 0 { 0.2 } else { 10f64.powi(-(*decimals as i32)).max(0.01) };
                let decimals = *decimals;
                let r = field(ui, text, &mut |ui, width| {
                    ui.add_sized(vec2(width, height), DragValue::new(value).range(range.clone()).max_decimals(decimals).speed(speed))
                });
                // Live: Zwischenwerte beim Ziehen sofort melden (ein Undo-Schritt bis zum Loslassen).
                // Sonst und beim Tippen erst melden, wenn Ziehen bzw. Bearbeiten vorbei ist.
                let id = egui::Id::new(("script-number-pending", window, i));
                let pending = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) || r.changed();
                let busy = r.dragged() || r.has_focus();
                dragging = *live && r.dragged() && r.changed();
                changed = pending && !busy;
                ui.data_mut(|d| d.insert_temp(id, pending && busy));
                Some(r)
            }
            WidgetKind::Choice { text, options, selected } => {
                let before = *selected;
                let r = field(ui, text, &mut |ui, width| {
                    ComboBox::from_id_salt(("script-choice", window, i))
                        .selected_text(options.get(*selected).map_or("", String::as_str))
                        .width(width - ui.spacing().button_padding.x * 2.0)
                        .show_ui(ui, |ui| {
                            for (k, o) in options.iter().enumerate() {
                                ui.selectable_value(selected, k, o.as_str());
                            }
                        })
                        .response
                });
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
    if dragging {
        events.push(UiEvent::Dragging { window, widget: i });
    }
    if changed {
        events.push(UiEvent::Changed { window, widget: i });
    }
}
