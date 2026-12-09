//! Konsole: reine Log-Ausgabe aller Crates (wie im GE). Scripting kommt später als eigenes Fenster.

use eframe::egui::{self, Color32, RichText, TextStyle};
use egui_phosphor::regular as icons;
use tracing::Level;

use crate::logging::LogBuffer;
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

fn level_color(theme: &Theme, l: Level) -> Color32 {
    match l {
        Level::ERROR => theme.error.c(),
        Level::WARN => theme.warn.c(),
        Level::INFO => theme.text.c(),
        _ => theme.text_weak.c(),
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut ConsoleState, theme: &Theme) {
    // Werkzeugleiste
    ui.horizontal_wrapped(|ui| {
        ui.toggle_value(&mut st.show_error, format!("{} Fehler", icons::X_CIRCLE));
        ui.toggle_value(&mut st.show_warn, format!("{} Warnungen", icons::WARNING));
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

    let log_height = (ui.available_height() - 8.0).max(0.0);
    let row_height = ui.text_style_height(&TextStyle::Monospace) + 1.0;

    // Gefilterte Einträge sammeln (Lock nur kurz halten).
    let filter = st.filter.to_lowercase();
    let rows: Vec<(f32, Level, String, String)> = st.logs.with_entries(|entries| {
        entries
            .iter()
            .filter(|e| st.level_visible(e.level))
            .filter(|e| filter.is_empty() || e.message.to_lowercase().contains(&filter) || e.target.contains(&filter))
            .map(|e| (e.time, e.level, e.target.clone(), e.message.clone()))
            .collect()
    });

    egui::Frame::new()
        .fill(theme.bg_input.c())
        .corner_radius(theme.corner_radius)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_height(log_height);
            egui::ScrollArea::both()
                .id_salt("console-log")
                .max_height(log_height)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show_rows(ui, row_height, rows.len(), |ui, range| {
                    for (time, level, target, msg) in &rows[range] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{time:8.2}")).monospace().weak());
                            if st.show_target {
                                ui.label(RichText::new(target).monospace().weak());
                            }
                            ui.add(egui::Label::new(RichText::new(msg).monospace().color(level_color(theme, *level))).extend());
                        });
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_filter() {
        let mut c = ConsoleState::new(LogBuffer::default());
        assert!(c.level_visible(Level::ERROR) && !c.level_visible(Level::DEBUG));
        c.show_debug = true;
        assert!(c.level_visible(Level::TRACE));
    }
}
