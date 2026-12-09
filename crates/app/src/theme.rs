//! Zentrales Theme für die dunkle Editor-Oberfläche. Alle Farben der UI kommen von hier,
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
    /// Radius der normalen Bedienelemente. Außenrahmen ergänzen ihren Innenabstand.
    pub corner_radius: u8,
    pub font_size: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            name: "Graphit".into(),
            bg_app: Rgb::hex(0x17191c),
            bg_panel: Rgb::hex(0x222529),
            bg_tabbar: Rgb::hex(0x1d2024),
            bg_input: Rgb::hex(0x191c20),
            widget: Rgb::hex(0x2c3035),
            widget_hover: Rgb::hex(0x363b41),
            widget_active: Rgb::hex(0x3c444c),
            border: Rgb::hex(0x363b42),
            text: Rgb::hex(0xd0d4da),
            text_strong: Rgb::hex(0xf1f3f5),
            text_weak: Rgb::hex(0xa6aeb8),
            accent: Rgb::hex(0x9bafbf),
            warn: Rgb::hex(0xd5b587),
            error: Rgb::hex(0xe4a39e),
            corner_radius: 6,
            font_size: 13.0,
        }
    }
}

impl Theme {
    pub const CONSOLE_WARNING: Rgb = Rgb::hex(0xe5c46e);
    pub const CONSOLE_ERROR: Rgb = Rgb::hex(0xee928e);
    pub const CONSOLE_SUCCESS: Rgb = Rgb::hex(0x9bc7a3);

    /// Bisheriges Standard-Theme zum Erkennen unveränderter gespeicherter Farbwerte.
    pub(crate) fn legacy_black() -> Self {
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

    pub fn selection_fill(&self, background: Rgb) -> Color32 {
        background.c().lerp_to_gamma(self.accent.c(), 0.19)
    }

    pub fn control_radius(&self) -> CornerRadius {
        CornerRadius::same(self.corner_radius)
    }

    pub fn compact_radius(&self) -> CornerRadius {
        CornerRadius::same(self.corner_radius.saturating_sub(2))
    }

    /// Setzt egui-Visuals und Textgrößen.
    pub fn apply(&self, ctx: &egui::Context) {
        let mut style = (*ctx.global_style()).clone();
        let control_radius = self.control_radius();
        const WINDOW_PADDING: u8 = 8;
        const MENU_PADDING: u8 = 5;
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.weak_text_color = Some(self.text_weak.c());
        v.panel_fill = self.bg_panel.c();
        v.window_fill = self.bg_panel.c();
        v.window_stroke = Stroke::new(1.0, self.border.c());
        v.window_corner_radius = control_radius + WINDOW_PADDING;
        v.menu_corner_radius = control_radius + MENU_PADDING;
        v.extreme_bg_color = self.bg_input.c();
        v.text_edit_bg_color = Some(self.bg_input.c());
        v.faint_bg_color = self.bg_panel.c().lerp_to_gamma(self.widget.c(), 0.55);
        v.code_bg_color = self.bg_input.c();
        v.warn_fg_color = self.warn.c();
        v.error_fg_color = self.error.c();
        v.hyperlink_color = self.accent.c();
        v.selection.bg_fill = self.selection_fill(self.widget);
        v.selection.stroke = Stroke::new(1.0, self.text_strong.c());
        v.window_shadow = egui::Shadow {
            offset: [0, 5],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(112),
        };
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
        w.hovered.bg_stroke = Stroke::new(1.0, self.border.c().lerp_to_gamma(self.text_weak.c(), 0.26));
        w.hovered.fg_stroke = Stroke::new(1.5, self.text_strong.c());
        w.active.bg_fill = self.widget_active.c();
        w.active.weak_bg_fill = self.widget_active.c();
        w.active.bg_stroke = Stroke::new(1.0, self.accent.c());
        w.active.fg_stroke = Stroke::new(1.5, self.text_strong.c());
        w.open.bg_fill = self.widget_active.c();
        w.open.weak_bg_fill = self.widget_hover.c();
        w.open.bg_stroke = Stroke::new(1.0, self.border.c());
        w.open.fg_stroke = Stroke::new(1.0, self.text_strong.c());
        for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            wv.corner_radius = control_radius;
            wv.expansion = 0.0;
        }

        let fs = self.font_size;
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(fs - 1.0)),
            (TextStyle::Body, FontId::proportional(fs)),
            (TextStyle::Button, FontId::proportional(fs)),
            (TextStyle::Heading, FontId::proportional(fs + 4.0)),
            (TextStyle::Monospace, FontId::monospace(fs - 1.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.interact_size.y = fs + 9.0;
        style.spacing.window_margin = egui::Margin::same(WINDOW_PADDING as i8);
        style.spacing.menu_margin = egui::Margin::same(MENU_PADDING as i8);
        ctx.set_global_style(style);
    }

    /// Dock-Stil passend zum Theme.
    pub fn dock_style(&self, egui_style: &egui::Style) -> egui_dock::Style {
        const TAB_BAR_PADDING: u8 = 3;
        let tab_radius = self.compact_radius();
        let mut s = egui_dock::Style::from_egui(egui_style);
        s.main_surface_border_stroke = Stroke::NONE;
        s.main_surface_border_rounding = CornerRadius::ZERO;
        s.separator.width = 4.0;
        s.separator.color_idle = self.bg_app.c();
        s.separator.color_hovered = self.border.c().lerp_to_gamma(self.accent.c(), 0.35);
        s.separator.color_dragged = self.accent.c();
        s.tab_bar.bg_fill = self.bg_tabbar.c();
        s.tab_bar.hline_color = self.border.c();
        s.tab_bar.height = self.font_size + 17.0;
        s.tab_bar.inner_margin = egui::Margin::same(TAB_BAR_PADDING as i8);
        s.tab_bar.corner_radius = tab_radius + TAB_BAR_PADDING;
        s.tab.spacing = 3.0;
        s.tab.hline_below_active_tab_name = true;
        s.tab.tab_body.inner_margin = egui::Margin::same(8);
        s.tab.tab_body.bg_fill = self.bg_panel.c();
        s.tab.tab_body.stroke = Stroke::NONE;
        s.tab.tab_body.corner_radius = CornerRadius::ZERO;
        s.tab.active.bg_fill = self.widget.c();
        s.tab.active.text_color = self.text_strong.c();
        s.tab.active.outline_color = self.border.c();
        s.tab.focused.bg_fill = self.selection_fill(self.widget);
        s.tab.focused.text_color = self.text_strong.c();
        s.tab.focused.outline_color = self.border.c().lerp_to_gamma(self.accent.c(), 0.35);
        s.tab.inactive.bg_fill = Color32::TRANSPARENT;
        s.tab.inactive.text_color = self.text_weak.c();
        s.tab.inactive.outline_color = Color32::TRANSPARENT;
        s.tab.hovered.bg_fill = self.widget_hover.c();
        s.tab.hovered.text_color = self.text.c();
        s.tab.hovered.outline_color = self.border.c();
        for state in [&mut s.tab.active, &mut s.tab.focused, &mut s.tab.inactive, &mut s.tab.hovered] {
            state.corner_radius = tab_radius;
        }
        s.tab.active_with_kb_focus = s.tab.active.clone();
        s.tab.focused_with_kb_focus = s.tab.focused.clone();
        s.tab.inactive_with_kb_focus = s.tab.inactive.clone();
        for state in [&mut s.tab.active_with_kb_focus, &mut s.tab.focused_with_kb_focus, &mut s.tab.inactive_with_kb_focus] {
            state.outline_color = self.accent.c();
        }
        s.overlay.selection_color = self.accent.c().gamma_multiply(0.25);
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
        let t = Theme::default();
        let s = ron::to_string(&t).unwrap();
        let back: Theme = ron::from_str(&s).unwrap();
        assert_eq!(t, back);
    }

    #[test]
    fn missing_fields_fall_back_to_default() {
        let t: Theme = ron::from_str("(name: \"X\")").unwrap();
        assert_eq!(t.name, "X");
        assert_eq!(t.bg_panel, Theme::default().bg_panel);
    }

    #[test]
    fn theme_is_dark() {
        let t = Theme::default();
        for c in [t.bg_app, t.bg_panel, t.bg_tabbar, t.bg_input] {
            assert!(c.0 < 0x30 && c.1 < 0x30 && c.2 < 0x30, "{c:?} ist kein dunkler Farbton");
        }
    }
}
