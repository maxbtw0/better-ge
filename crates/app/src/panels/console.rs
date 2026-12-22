//! Log-Ausgabe aller Crates.

use eframe::egui::{self, Color32, RichText, TextStyle};
use egui_phosphor::regular as icons;
use tracing::Level;

use crate::logging::{LogBuffer, LogEntry};
use crate::theme::Theme;

pub struct ConsoleState {
    pub logs: LogBuffer,
    pub filter: String,
    pub show_error: bool,
    pub show_warn: bool,
    pub show_info: bool,
    pub show_debug: bool,
    pub show_target: bool,
}

impl ConsoleState {
    pub fn new(logs: LogBuffer) -> Self {
        Self {
            logs,
            filter: String::new(),
            show_error: true,
            show_warn: true,
            show_info: true,
            show_debug: false,
            show_target: false,
        }
    }

    fn level_visible(&self, l: Level) -> bool {
        match l {
            Level::ERROR => self.show_error,
            Level::WARN => self.show_warn,
            Level::INFO => self.show_info,
            _ => self.show_debug,
        }
    }
}

fn entry_style(theme: &Theme, entry: &LogEntry) -> (&'static str, Color32) {
    match entry.level {
        Level::ERROR => ("FEHLER", theme.error.c()),
        Level::WARN => ("WARN", theme.warn.c()),
        Level::INFO if entry.success => ("OK", theme.success.c()),
        Level::INFO => ("INFO", theme.text.c()),
        Level::DEBUG => ("DEBUG", theme.text_weak.c()),
        Level::TRACE => ("TRACE", theme.text_weak.c()),
    }
}

fn severity_filter(ui: &mut egui::Ui, name: &str, icon: &str, show: &mut bool, color: Color32) {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        let surface = visuals.panel_fill;
        let text = if *show {
            color.lerp_to_gamma(visuals.strong_text_color(), 0.24)
        } else {
            visuals.weak_text_color().lerp_to_gamma(color, 0.45)
        };
        let (idle, hover, pressed, border) = if *show {
            (0.16, 0.23, 0.27, 0.45)
        } else {
            (0.03, 0.10, 0.14, 0.23)
        };
        for (state, fill, outline) in [
            (&mut visuals.widgets.inactive, idle, border),
            (&mut visuals.widgets.hovered, hover, border + 0.19),
            (&mut visuals.widgets.active, pressed, 0.88),
        ] {
            state.weak_bg_fill = surface.lerp_to_gamma(color, fill);
            state.bg_stroke = egui::Stroke::new(1.0, surface.lerp_to_gamma(color, outline));
        }

        let label = RichText::new(format!("{icon} {name}")).color(text);
        let mut response = ui.button(label);
        if response.clicked() {
            *show = !*show;
            response.mark_changed();
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), *show, name)
        });
    });
}

pub fn ui(ui: &mut egui::Ui, st: &mut ConsoleState, theme: &Theme) {
    // Werkzeugleiste
    ui.horizontal_wrapped(|ui| {
        severity_filter(
            ui,
            "Fehler",
            icons::X_CIRCLE,
            &mut st.show_error,
            theme.error.c(),
        );
        severity_filter(
            ui,
            "Warnungen",
            icons::WARNING,
            &mut st.show_warn,
            theme.warn.c(),
        );
        ui.toggle_value(&mut st.show_info, format!("{} Info", icons::INFO));
        ui.toggle_value(&mut st.show_debug, format!("{} Debug", icons::BUG));
        ui.toggle_value(&mut st.show_target, "Quelle");
        ui.separator();
        ui.label(RichText::new(icons::MAGNIFYING_GLASS).weak());
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filtern").desired_width(132.0));
        if ui.button(format!("{} Leeren", icons::BROOM)).clicked() {
            st.logs.clear();
        }
    });
    ui.separator();

    const LOG_PADDING: u8 = 6;
    let log_height = (ui.available_height() - 2.0 * f32::from(LOG_PADDING)).max(0.0);
    let row_height = ui.text_style_height(&TextStyle::Monospace) + 1.0;

    // Nur Nummern der gefilterten Einträge sammeln; kopiert werden die sichtbaren Zeilen (Lock nur kurz halten).
    let filter = st.filter.to_lowercase();
    let rows: Vec<usize> = st.logs.with_entries(|entries| {
        entries
            .iter()
            .enumerate()
            .filter(|(_, e)| st.level_visible(e.level))
            .filter(|(_, e)| filter.is_empty() || e.message.to_lowercase().contains(&filter) || e.target.contains(&filter))
            .map(|(i, _)| i)
            .collect()
    });

    egui::Frame::new()
        .fill(theme.bg_input.c())
        .corner_radius(theme.compact_radius() + LOG_PADDING)
        .inner_margin(egui::Margin::same(LOG_PADDING as i8))
        .show(ui, |ui| {
            ui.set_min_height(log_height);
            // `horizontal` verwendet interact_size als Mindesthöhe. Die Virtualisierung
            // und die gezeichnete Zeile müssen denselben Zeilenabstand haben.
            ui.spacing_mut().interact_size.y = row_height;
            egui::ScrollArea::both()
                .id_salt("console-log")
                .max_height(log_height)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show_rows(ui, row_height, rows.len(), |ui, range| {
                    let visible: Vec<LogEntry> = st.logs.with_entries(|entries| rows[range].iter().filter_map(|&i| entries.get(i).cloned()).collect());
                    for entry in &visible {
                        let (level, color) = entry_style(theme, entry);
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(RichText::new(format!("{:8.2}", entry.time)).monospace().weak()).extend());
                            ui.add(egui::Label::new(RichText::new(format!("{level:6}")).monospace().color(color)).extend());
                            if st.show_target {
                                ui.add(egui::Label::new(RichText::new(&entry.target).monospace().weak()).extend());
                            }
                            ui.add(egui::Label::new(RichText::new(&entry.message).monospace().color(color)).extend());
                        });
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_rows_keep_the_virtual_row_spacing_at_small_panel_heights() {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut state = ConsoleState::new(LogBuffer::default());
        for i in 0..40 {
            state.logs.push(LogEntry {
                time: i as f32,
                level: Level::INFO,
                success: false,
                target: "test".into(),
                message: format!("Testzeile {i:02}"),
            });
        }
        for height in [137.0, 157.0, 178.0, 203.0] {
            let mut last = None;
            for frame in 0..6 {
                let mut expected = 0.0;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(740.0, height))),
                        ..Default::default()
                    },
                    |ui| {
                        expected = ui.text_style_height(&TextStyle::Monospace) + 1.0 + ui.spacing().item_spacing.y;
                        super::ui(ui, &mut state, &theme);
                    },
                );
                let rows: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                    egui::Shape::Text(text) if text.galley.text().starts_with("Testzeile ") => {
                        Some((text.galley.text().to_owned(), text.pos.y))
                    }
                    _ => None,
                }).collect();
                if frame >= 3 {
                    assert!(rows.len() >= 2, "{height}: {rows:?}");
                    for pair in rows.windows(2) {
                        let spacing = pair[1].1 - pair[0].1;
                        assert!((spacing - expected).abs() <= 1.0, "{height}: Zeilenabstand {spacing}, erwartet {expected}");
                    }
                    if let Some(last) = last.replace(rows.clone()) {
                        assert_eq!(last, rows, "Textpositionen ändern sich bei gleichbleibender Höhe {height}");
                    }
                }
            }
        }
    }

    #[test]
    fn level_filter() {
        let mut c = ConsoleState::new(LogBuffer::default());
        assert!(c.level_visible(Level::ERROR) && !c.level_visible(Level::DEBUG));
        c.show_debug = true;
        assert!(c.level_visible(Level::TRACE));
    }

    #[test]
    fn severity_filters_keep_distinct_fills_when_hovered_or_toggled() {
        let theme = Theme::default();
        for (name, icon, color) in [
            ("Fehler", icons::X_CIRCLE, theme.error.c()),
            ("Warnungen", icons::WARNING, theme.warn.c()),
        ] {
            let ctx = egui::Context::default();
            theme.apply(&ctx);
            let mut shown = true;
            let mut frame = |events| {
                let output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            severity_filter(ui, name, icon, &mut shown, color)
                        });
                    },
                );
                let fill = output
                    .shapes
                    .iter()
                    .find_map(|clipped| match &clipped.shape {
                        egui::Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => {
                            Some((rect.rect.center(), rect.fill))
                        }
                        _ => None,
                    })
                    .expect("Farbige Schaltfläche");
                (fill, shown)
            };

            let ((pos, idle), _) = frame(Vec::new());
            let ((_, hovered), _) = frame(vec![egui::Event::PointerMoved(pos)]);
            assert_ne!(idle, hovered, "Hover für {name}");

            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![click(true)]);
            assert!(!frame(vec![click(false)]).1);
            let ((_, off_hovered), _) = frame(Vec::new());
            let ((_, off_idle), _) =
                frame(vec![egui::Event::PointerMoved(pos + egui::vec2(0.0, 40.0))]);
            assert_ne!(
                off_idle, off_hovered,
                "Hover für ausgeschalteten Filter {name}"
            );
            assert_ne!(hovered, off_hovered, "Auswahlzustand für {name}");
        }
    }
}
