//! Zentrales Theme (Dark Mode, nahezu schwarz). Alle Farben der UI kommen von hier,
//! damit später ein Theme-Editor nur diese Struktur bearbeiten muss.

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};
use serde::{Deserialize, Serialize};

/// RGB-Farbe (sRGB, 0–255), serialisierbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Self {
        Self((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    pub fn c(self) -> Color32 {
        Color32::from_rgb(self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    /// Hintergrund hinter allem (Menü-/Statusleiste, Dock-Trennlinien).
    pub bg_app: Rgb,
    /// Inhalt der Dock-Fenster.
    pub bg_panel: Rgb,
    /// Tab-Leisten.
    pub bg_tabbar: Rgb,
    /// Eingabefelder, Konsole.
    pub bg_input: Rgb,
    pub widget: Rgb,
    pub widget_hover: Rgb,
    pub widget_active: Rgb,
    pub border: Rgb,
    pub text: Rgb,
    pub text_strong: Rgb,
    pub text_weak: Rgb,
    pub accent: Rgb,
    pub warn: Rgb,
    pub error: Rgb,
    pub corner_radius: u8,
    pub font_size: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::black()
    }
}

impl Theme {
    /// Standard: nahezu schwarz, gedämpfte Grautöne, blauer Akzent.
    pub fn black() -> Self {
        Self {
            name: "Schwarz".into(),
            bg_app: Rgb::hex(0x050506),
            bg_panel: Rgb::hex(0x0c0c0e),
            bg_tabbar: Rgb::hex(0x08080a),
            bg_input: Rgb::hex(0x030304),
            widget: Rgb::hex(0x1a1a1e),
            widget_hover: Rgb::hex(0x26262c),
            widget_active: Rgb::hex(0x30303a),
            border: Rgb::hex(0x202024),
            text: Rgb::hex(0xc8c8cc),
            text_strong: Rgb::hex(0xf0f0f2),
            text_weak: Rgb::hex(0x7a7a82),
            accent: Rgb::hex(0x3d7fd9),
            warn: Rgb::hex(0xe0a53a),
            error: Rgb::hex(0xe0524a),
            corner_radius: 3,
            font_size: 13.0,
        }
    }

    /// Setzt egui-Visuals und Textgrößen.
    pub fn apply(&self, ctx: &egui::Context) {
        let mut style = (*ctx.global_style()).clone();
        let r = CornerRadius::same(self.corner_radius);
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = None;
        v.panel_fill = self.bg_panel.c();
        v.window_fill = self.bg_panel.c();
        v.window_stroke = Stroke::new(1.0, self.border.c());
        v.window_corner_radius = r;
        v.menu_corner_radius = r;
        v.extreme_bg_color = self.bg_input.c();
        v.text_edit_bg_color = Some(self.bg_input.c());
        v.faint_bg_color = Rgb::hex(0x121215).c();
        v.code_bg_color = self.bg_input.c();
        v.warn_fg_color = self.warn.c();
        v.error_fg_color = self.error.c();
        v.hyperlink_color = self.accent.c();
        v.selection.bg_fill = self.accent.c().gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, self.text_strong.c());
        v.window_shadow = egui::Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(160) };
        v.popup_shadow = v.window_shadow;

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.bg_panel.c();
        w.noninteractive.weak_bg_fill = self.bg_panel.c();
        w.noninteractive.bg_stroke = Stroke::new(1.0, self.border.c());
        w.noninteractive.fg_stroke = Stroke::new(1.0, self.text.c());
        w.inactive.bg_fill = self.widget.c();
        w.inactive.weak_bg_fill = self.widget.c();
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, self.text.c());
        w.hovered.bg_fill = self.widget_hover.c();
        w.hovered.weak_bg_fill = self.widget_hover.c();
        w.hovered.bg_stroke = Stroke::new(1.0, self.border.c().gamma_multiply(2.0));
        w.hovered.fg_stroke = Stroke::new(1.5, self.text_strong.c());
        w.active.bg_fill = self.widget_active.c();
        w.active.weak_bg_fill = self.widget_active.c();
        w.active.bg_stroke = Stroke::new(1.0, self.accent.c());
        w.active.fg_stroke = Stroke::new(1.5, self.text_strong.c());
        w.open.bg_fill = self.widget_active.c();
        w.open.weak_bg_fill = self.widget_hover.c();
        w.open.fg_stroke = Stroke::new(1.0, self.text_strong.c());
        for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            wv.corner_radius = r;
        }

        let fs = self.font_size;
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(fs - 3.0)),
            (TextStyle::Body, FontId::proportional(fs)),
            (TextStyle::Button, FontId::proportional(fs)),
            (TextStyle::Heading, FontId::proportional(fs + 4.0)),
            (TextStyle::Monospace, FontId::monospace(fs - 1.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(6.0, 2.0);
        style.spacing.interact_size.y = fs + 7.0;
        ctx.set_global_style(style);
    }

    /// Dock-Stil passend zum Theme.
    pub fn dock_style(&self, egui_style: &egui::Style) -> egui_dock::Style {
        let mut s = egui_dock::Style::from_egui(egui_style);
        s.main_surface_border_stroke = Stroke::NONE;
        s.main_surface_border_rounding = CornerRadius::ZERO;
        s.separator.width = 2.0;
        s.separator.color_idle = self.bg_app.c();
        s.separator.color_hovered = self.accent.c().gamma_multiply(0.7);
        s.separator.color_dragged = self.accent.c();
        s.tab_bar.bg_fill = self.bg_tabbar.c();
        s.tab_bar.hline_color = self.border.c();
        s.tab_bar.height = self.font_size + 11.0;
        s.tab_bar.corner_radius = CornerRadius::ZERO;
        s.tab.tab_body.bg_fill = self.bg_panel.c();
        s.tab.tab_body.stroke = Stroke::NONE;
        s.tab.tab_body.corner_radius = CornerRadius::ZERO;
        s.tab.active.bg_fill = self.bg_panel.c();
        s.tab.active.text_color = self.text_strong.c();
        s.tab.active.outline_color = self.border.c();
        s.tab.focused.bg_fill = self.bg_panel.c();
        s.tab.focused.text_color = self.text_strong.c();
        s.tab.focused.outline_color = self.accent.c().gamma_multiply(0.8);
        s.tab.inactive.bg_fill = self.bg_tabbar.c();
        s.tab.inactive.text_color = self.text_weak.c();
        s.tab.inactive.outline_color = Color32::TRANSPARENT;
        s.tab.hovered.bg_fill = self.widget.c();
        s.tab.hovered.text_color = self.text.c();
        s.tab.hovered.outline_color = self.border.c();
        s.overlay.selection_color = self.accent.c().gamma_multiply(0.35);
        s.buttons.close_tab_color = self.text_weak.c();
        s.buttons.close_tab_active_color = self.text_strong.c();
        s.buttons.close_tab_bg_fill = self.widget_hover.c();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_roundtrips_through_ron() {
        let t = Theme::black();
        let s = ron::to_string(&t).unwrap();
        let back: Theme = ron::from_str(&s).unwrap();
        assert_eq!(t, back);
    }

    #[test]
    fn missing_fields_fall_back_to_default() {
        let t: Theme = ron::from_str("(name: \"X\")").unwrap();
        assert_eq!(t.name, "X");
        assert_eq!(t.bg_panel, Theme::black().bg_panel);
    }

    #[test]
    fn theme_is_dark() {
        let t = Theme::black();
        for c in [t.bg_app, t.bg_panel, t.bg_tabbar, t.bg_input] {
            assert!(c.0 < 0x18 && c.1 < 0x18 && c.2 < 0x18, "{c:?} ist nicht (fast) schwarz");
        }
    }
}
