//! Zentrales Theme der Editor-Oberfläche. Alle Farben der UI kommen von hier.
//! Gespeichert wird nur die Appearance (Theme-Art, Akzentfarbe, Schriftgröße); die vollständige
//! Palette (Theme) wird daraus abgeleitet.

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
    /// Relative Helligkeit (0 = schwarz, 1 = weiß), grob nach Rec. 709 im Gamma-Raum.
    pub fn luma(self) -> f32 {
        (0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32) / 255.0
    }
}

/// Grundfarbschema der Oberfläche.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeKind {
    #[default]
    Graphite,
    /// Tiefes Schwarz („Mitternacht“).
    Black,
    /// Nachtblau; hieß früher „Mitternacht“ und wurde als `Midnight` gespeichert.
    #[serde(alias = "Midnight")]
    NightBlue,
    Light,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 4] = [ThemeKind::Graphite, ThemeKind::Black, ThemeKind::NightBlue, ThemeKind::Light];

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Graphite => t!("Graphite"),
            ThemeKind::Black => t!("Midnight"),
            ThemeKind::NightBlue => t!("Night blue"),
            ThemeKind::Light => t!("Light##theme"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ThemeKind::Graphite => t!("Neutral dark gray"),
            ThemeKind::Black => t!("Deep black"),
            ThemeKind::NightBlue => t!("Dark blue"),
            ThemeKind::Light => t!("Light for daylight"),
        }
    }

    pub fn is_dark(self) -> bool {
        self != ThemeKind::Light
    }
}

/// Grün des Better-GE-Logos (`assets/icon/betterGE.svg`), Standardakzent.
pub const LOGO_GREEN: Rgb = Rgb::hex(0xb3e02d);
/// Standardakzent bis Konfigurationsversion 1.
pub const OLD_DEFAULT_ACCENT: Rgb = Rgb::hex(0x4b8df8);

/// Vorgegebene Akzentfarben (Name, Farbe). Daneben ist jede eigene Farbe möglich.
pub const ACCENTS: [(&str, Rgb); 10] = [
    (i18n::tn!("Logo green"), LOGO_GREEN),
    (i18n::tn!("Blue"), OLD_DEFAULT_ACCENT),
    (i18n::tn!("Turquoise"), Rgb::hex(0x22b8b0)),
    (i18n::tn!("Green"), Rgb::hex(0x4cb86a)),
    (i18n::tn!("Yellow"), Rgb::hex(0xe8b931)),
    (i18n::tn!("Orange"), Rgb::hex(0xf0833a)),
    (i18n::tn!("Red"), Rgb::hex(0xe5534b)),
    (i18n::tn!("Pink"), Rgb::hex(0xe056a0)),
    (i18n::tn!("Purple"), Rgb::hex(0x8f6cf0)),
    (i18n::tn!("Steel"), Rgb::hex(0x9bafbf)),
];

/// Vom Nutzer wählbare Darstellung (wird in der Konfiguration gespeichert).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeKind,
    pub accent: Rgb,
    pub font_size: f32,
    /// Neutraler Hintergrund des Viewports (Szenen ohne Himmel).
    pub viewport_background: ViewportBackground,
}

/// Neutraler Viewport-Hintergrund (gilt, wo kein Himmel gezeichnet wird).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewportBackground {
    /// Dunkel bei dunklen Designs, hell beim hellen Design.
    #[default]
    Auto,
    /// Dunkelgrau wie in Blender.
    Dark,
    /// Hellgrau wie im GIANTS Editor.
    Light,
}

impl ViewportBackground {
    /// Dunkelgrau (sRGB), passend zu den dunklen Designs.
    pub const DARK_GREY: f32 = 57.0 / 255.0;
    /// Hellgrau des GIANTS Editors (sRGB), gemessen an GE-Screenshots.
    pub const LIGHT_GREY: f32 = 168.0 / 255.0;
}

pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 11.0..=17.0;

impl Default for Appearance {
    fn default() -> Self {
        Self { theme: ThemeKind::Graphite, accent: LOGO_GREEN, font_size: 13.0, viewport_background: ViewportBackground::Auto }
    }
}

impl Appearance {
    pub fn theme(&self) -> Theme {
        Theme::new(self.theme, self.accent, self.font_size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end()))
    }

    /// Grauwert (sRGB, 0–1) des neutralen Viewport-Hintergrunds.
    pub fn viewport_grey(&self) -> f32 {
        let dark = match self.viewport_background {
            ViewportBackground::Auto => self.theme.is_dark(),
            ViewportBackground::Dark => true,
            ViewportBackground::Light => false,
        };
        if dark { ViewportBackground::DARK_GREY } else { ViewportBackground::LIGHT_GREY }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub kind: ThemeKind,
    /// Hintergrund hinter allem (Dock-Trennlinien, Fensterhintergrund).
    pub bg_app: Rgb,
    /// Inhalt der Dock-Fenster.
    pub bg_panel: Rgb,
    /// Tab-, Menü-, Werkzeug- und Statusleisten.
    pub bg_tabbar: Rgb,
    /// Eingabefelder, Konsole.
    pub bg_input: Rgb,
    /// Abgesetzte Karten (z. B. Einstellungsgruppen).
    pub bg_card: Rgb,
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
    pub success: Rgb,
    /// Radius der normalen Bedienelemente. Außenrahmen ergänzen ihren Innenabstand.
    pub corner_radius: u8,
    pub font_size: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Appearance::default().theme()
    }
}

impl Theme {
    pub fn new(kind: ThemeKind, accent: Rgb, font_size: f32) -> Self {
        let h = Rgb::hex;
        let base = |[bg_app, bg_panel, bg_tabbar, bg_input, bg_card, widget, widget_hover, widget_active, border, text, text_strong, text_weak, warn, error, success]: [u32; 15]| Theme {
            kind,
            bg_app: h(bg_app),
            bg_panel: h(bg_panel),
            bg_tabbar: h(bg_tabbar),
            bg_input: h(bg_input),
            bg_card: h(bg_card),
            widget: h(widget),
            widget_hover: h(widget_hover),
            widget_active: h(widget_active),
            border: h(border),
            text: h(text),
            text_strong: h(text_strong),
            text_weak: h(text_weak),
            accent,
            warn: h(warn),
            error: h(error),
            success: h(success),
            corner_radius: 6,
            font_size,
        };
        match kind {
            ThemeKind::Graphite => base([
                0x16181b, 0x212428, 0x1b1e22, 0x181b1f, 0x272b30, 0x2e3237, 0x383d44, 0x40474f, 0x363b42, 0xd3d7dd, 0xf4f5f7, 0x949ca7,
                0xe2c072, 0xee9a94, 0x8fcb9c,
            ]),
            ThemeKind::Black => base([
                0x000000, 0x0a0a0b, 0x050506, 0x000000, 0x111113, 0x1a1a1d, 0x242428, 0x2e2e33, 0x222226, 0xd4d4d8, 0xf5f5f6, 0x8e8e96,
                0xe3c070, 0xf0928c, 0x8acf9c,
            ]),
            ThemeKind::NightBlue => base([
                0x090c12, 0x111622, 0x0d111a, 0x0a0d14, 0x171d2b, 0x1c2332, 0x252e41, 0x2e3a52, 0x232c3d, 0xcdd5e3, 0xf3f6fb, 0x8591a6,
                0xe6c278, 0xf0918b, 0x84d1a0,
            ]),
            ThemeKind::Light => base([
                0xd9dde3, 0xf5f6f8, 0xe8eaee, 0xffffff, 0xffffff, 0xe3e6eb, 0xd6dae1, 0xc9cfd8, 0xc5cbd4, 0x2a2f36, 0x0d1015, 0x5f6773,
                0x9a6400, 0xbf3129, 0x2a7f44,
            ]),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.kind.is_dark()
    }

    /// Akzentfarbe für Text, Linien und Symbole auf dem normalen Hintergrund (ausreichend Kontrast).
    pub fn accent_text(&self) -> Color32 {
        let a = self.accent;
        if self.is_dark() {
            if a.luma() < 0.45 { a.c().lerp_to_gamma(Color32::WHITE, 0.35) } else { a.c() }
        } else if a.luma() > 0.45 {
            // Sehr helle Töne wie das Logo-Grün brauchen auf hellem Grund mehr Schwarz.
            a.c().lerp_to_gamma(Color32::BLACK, if a.luma() > 0.65 { 0.52 } else { 0.4 })
        } else {
            a.c()
        }
    }

    /// Textfarbe auf vollflächigem Akzent (z. B. Hauptschaltfläche).
    pub fn on_accent(&self) -> Color32 {
        if self.accent.luma() > 0.6 { Color32::from_rgb(0x10, 0x12, 0x16) } else { Color32::WHITE }
    }

    /// Hintergrund markierter Einträge auf dem Untergrund "background".
    pub fn selection_fill(&self, background: Rgb) -> Color32 {
        background.c().lerp_to_gamma(self.accent.c(), if self.is_dark() { 0.3 } else { 0.22 })
    }

    pub fn control_radius(&self) -> CornerRadius {
        CornerRadius::same(self.corner_radius)
    }

    pub fn compact_radius(&self) -> CornerRadius {
        CornerRadius::same(self.corner_radius.saturating_sub(2))
    }

    /// Vollflächige Hauptschaltfläche in der Akzentfarbe (eine pro Dialog).
    pub fn primary_button<'a>(&self, text: impl Into<String>) -> egui::Button<'a> {
        egui::Button::new(egui::RichText::new(text.into()).strong().color(self.on_accent()))
            .fill(self.accent.c())
            .stroke(Stroke::NONE)
    }

    /// Setzt egui-Visuals und Textgrößen.
    pub fn apply(&self, ctx: &egui::Context) {
        let mut style = (*ctx.global_style()).clone();
        let control_radius = self.control_radius();
        const WINDOW_PADDING: u8 = 8;
        const MENU_PADDING: u8 = 5;
        let v = &mut style.visuals;
        *v = if self.is_dark() { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.override_text_color = None;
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
        v.hyperlink_color = self.accent_text();
        v.selection.bg_fill = self.selection_fill(self.widget);
        v.selection.stroke = Stroke::new(1.0, self.text_strong.c());
        v.window_shadow = egui::Shadow {
            offset: [0, 6],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(if self.is_dark() { 120 } else { 45 }),
        };
        v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: v.window_shadow.color };

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.bg_panel.c();
        w.noninteractive.weak_bg_fill = self.bg_panel.c();
        w.noninteractive.bg_stroke = Stroke::new(1.0, self.border.c());
        w.noninteractive.fg_stroke = Stroke::new(1.0, self.text.c());
        w.inactive.bg_fill = self.widget.c();
        w.inactive.weak_bg_fill = self.widget.c();
        w.inactive.bg_stroke = if self.is_dark() { Stroke::NONE } else { Stroke::new(1.0, self.border.c()) };
        w.inactive.fg_stroke = Stroke::new(1.0, self.text.c());
        w.hovered.bg_fill = self.widget_hover.c();
        w.hovered.weak_bg_fill = self.widget_hover.c();
        w.hovered.bg_stroke = Stroke::new(1.0, self.border.c().lerp_to_gamma(self.text_weak.c(), 0.3));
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
            (TextStyle::Small, FontId::proportional(fs - 1.5)),
            (TextStyle::Body, FontId::proportional(fs)),
            (TextStyle::Button, FontId::proportional(fs)),
            (TextStyle::Heading, FontId::proportional(fs + 6.0)),
            (TextStyle::Monospace, FontId::monospace(fs - 1.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        // Obergrenze jeder Klappliste: egui misst sie darin aus (Standard 400), `ComboBox::height` allein reicht nicht
        style.spacing.default_area_size.y = 800.0;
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
        s.separator.color_hovered = self.border.c().lerp_to_gamma(self.accent.c(), 0.5);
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
        s.tab.focused.outline_color = self.border.c().lerp_to_gamma(self.accent.c(), 0.6);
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
        // Andock-Kreuz: gleiche Maße wie beim Ziehen in andere Fenster, großzügige Trefferflächen.
        s.overlay.overlay_type = egui_dock::OverlayType::Widgets;
        s.overlay.button_spacing = crate::app::window_drag::BUTTON_SPACING;
        s.overlay.max_button_size = crate::app::window_drag::MAX_BUTTON_SIZE;
        s.overlay.feel.interact_expansion = crate::app::window_drag::HIT_EXPANSION;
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
    fn appearance_roundtrips_through_ron() {
        let a = Appearance { theme: ThemeKind::NightBlue, accent: Rgb(1, 2, 3), font_size: 14.0, viewport_background: ViewportBackground::Dark };
        let s = ron::to_string(&a).unwrap();
        let back: Appearance = ron::from_str(&s).unwrap();
        assert_eq!(a, back);
    }

    #[test]
    fn old_midnight_setting_stays_night_blue() {
        let a: Appearance = ron::from_str("(theme: Midnight)").unwrap();
        assert_eq!(a.theme, ThemeKind::NightBlue);
        assert!(ron::to_string(&a).unwrap().contains("NightBlue"));
    }

    #[test]
    fn viewport_background_is_selectable_independent_of_theme() {
        const DARK: f32 = ViewportBackground::DARK_GREY;
        const LIGHT: f32 = ViewportBackground::LIGHT_GREY;
        let with = |theme, viewport_background| Appearance { theme, viewport_background, ..Appearance::default() };
        assert_eq!(with(ThemeKind::Graphite, ViewportBackground::Auto).viewport_grey(), DARK);
        assert_eq!(with(ThemeKind::Light, ViewportBackground::Auto).viewport_grey(), LIGHT);
        assert_eq!(with(ThemeKind::Light, ViewportBackground::Dark).viewport_grey(), DARK);
        assert_eq!(with(ThemeKind::Black, ViewportBackground::Light).viewport_grey(), LIGHT);
        // Ältere Konfigurationen ohne das Feld: nach Design.
        let old: Appearance = ron::from_str("(theme: Graphite)").unwrap();
        assert_eq!(old.viewport_background, ViewportBackground::Auto);
    }

    #[test]
    fn midnight_is_neutral_black() {
        let t = Theme::new(ThemeKind::Black, ACCENTS[0].1, 13.0);
        for c in [t.bg_app, t.bg_panel, t.bg_tabbar, t.bg_input, t.bg_card, t.widget, t.border] {
            assert!(c.luma() < 0.16, "{c:?} ist nicht tiefschwarz");
            let spread = c.0.max(c.1).max(c.2) - c.0.min(c.1).min(c.2);
            assert!(spread <= 6, "{c:?} hat einen Farbstich");
        }
        assert_eq!(t.bg_app, Rgb(0, 0, 0));
    }

    #[test]
    fn missing_fields_fall_back_to_default() {
        let a: Appearance = ron::from_str("(theme: Light)").unwrap();
        assert_eq!(a.theme, ThemeKind::Light);
        assert_eq!(a.accent, Appearance::default().accent);
    }

    #[test]
    fn dark_themes_are_dark_and_light_theme_is_light() {
        for kind in ThemeKind::ALL {
            let t = Theme::new(kind, ACCENTS[0].1, 13.0);
            for c in [t.bg_app, t.bg_panel, t.bg_tabbar, t.bg_input] {
                assert_eq!(c.luma() < 0.2, kind.is_dark(), "{kind:?}: {c:?}");
            }
            // Text hebt sich in jedem Theme deutlich vom Panel ab, schwacher Text weniger stark.
            let contrast = |c: Rgb| (c.luma() - t.bg_panel.luma()).abs();
            assert!(contrast(t.text_strong) > contrast(t.text) && contrast(t.text) > contrast(t.text_weak), "{kind:?}");
            assert!(contrast(t.text_weak) > 0.3, "{kind:?}");
        }
    }

    #[test]
    fn accent_text_stays_readable_on_every_theme() {
        for kind in ThemeKind::ALL {
            for (name, accent) in ACCENTS {
                let t = Theme::new(kind, accent, 13.0);
                let a = t.accent_text();
                let luma = Rgb(a.r(), a.g(), a.b()).luma();
                assert!((luma - t.bg_panel.luma()).abs() > 0.25, "{kind:?}/{name}: {luma}");
            }
        }
    }
}
