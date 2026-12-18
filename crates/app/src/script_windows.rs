//! Zeichnet die Fenster der Python-Skripte (`ge.Window`, Modell in `scripting::ui`) und meldet Klicks und
//! Änderungen zurück.

use eframe::egui::{self, vec2, ComboBox, DragValue, RichText, ScrollArea, TextEdit};
use scripting::ui::{UiEvent, Widget, WidgetKind};

/// Alle Skriptfenster für diesen Frame; liefert die Ereignisse (Callbacks laufen danach, ohne Lock).
pub fn show(ctx: &egui::Context) -> Vec<UiEvent> {
    let mut events = Vec::new();
    if !scripting::ui::has_windows() {
        return events;
    }
    scripting::ui::with_windows(|windows| {
        for w in windows.iter_mut() {
            let mut open = true;
            let mut window = egui::Window::new(w.title.as_str())
                // Über den Titel, damit ein neu gebautes Fenster (erneuter Skriptlauf) seine Position behält.
                .id(egui::Id::new(("script-window", w.title.as_str())))
                .open(&mut open)
                .collapsible(true)
                .resizable(false);
            if let Some(width) = w.width {
                window = window.default_width(width);
            }
            if let Some(height) = w.height {
                window = window.default_height(height);
            }
            let id = w.id;
            window.show(ctx, |ui| draw(ui, id, &mut w.widgets, 0, &mut events));
            if !open {
                events.push(UiEvent::Closed { window: id });
            }
        }
    });
    events
}

fn draw(ui: &mut egui::Ui, window: u64, widgets: &mut [Widget], i: usize, events: &mut Vec<UiEvent>) {
    let enabled = widgets[i].enabled;
    let width = widgets[i].width;
    let children = widgets[i].children.clone();
    let mut container = |ui: &mut egui::Ui, widgets: &mut [Widget]| {
        if let Some(w) = width {
            ui.set_min_width(w);
        }
        for c in &children {
            draw(ui, window, widgets, *c, events);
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
            WidgetKind::Button { text } => {
                let r = ui.add(egui::Button::new(text.as_str()).min_size(size));
                clicked = r.clicked();
                Some(r)
            }
            WidgetKind::Separator => {
                ui.separator();
                None
            }
            WidgetKind::TextArea { value, read_only } => {
                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                let height = w.height.unwrap_or(row * 8.0);
                let width = w.width.unwrap_or_else(|| ui.available_width());
                let r = ScrollArea::both()
                    .id_salt(("script-text", window, i))
                    .max_height(height)
                    .min_scrolled_height(height)
                    .max_width(width)
                    .show(ui, |ui| {
                        let rows = (height / row).floor().max(1.0) as usize;
                        let edit = |t| {
                            TextEdit::multiline(t).font(egui::TextStyle::Monospace).desired_width(width).desired_rows(rows)
                        };
                        if *read_only {
                            ui.add(edit(&mut value.as_str()))
                        } else {
                            ui.add(edit(value))
                        }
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
            WidgetKind::Number { text, value, min, max, decimals } => {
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
                changed = r.changed();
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
            WidgetKind::Column | WidgetKind::Row | WidgetKind::Group { .. } => None,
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
