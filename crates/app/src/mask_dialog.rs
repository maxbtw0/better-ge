//! Bit-Dialog wie im GE („…“ neben einem Hex-Feld): Checkboxen, Bin/Hex/Dez, Alle entfernen/einstellen.

use eframe::egui;
use scene::attributes::parse_hex_input;
use scene::collision::CollisionFlags;
use scene::navmesh::BASEGAME_MASK;

use crate::dialog::{bar, dialog, Kind};
use crate::panels::attributes::{bit_label, commit_edit};
use crate::panels::widgets::{form_row, FOOTER_BUTTON};
use crate::theme::Theme;

/// Der GE nutzt für Navigationsmeshes nur die unteren acht Bits.
pub const NAV_MESH_BITS: u32 = 0xff;
pub const NAV_MESH_PRESETS: &[(&str, u32)] = &[(i18n::tn!("All (ff)"), 0xff), (i18n::tn!("Base game barns (fe)"), BASEGAME_MASK)];

const LABEL: f32 = 110.0;

pub struct MaskDialog {
    title: String,
    value: u32,
    /// Wählbare Bits, die übrigen sind ausgegraut.
    usable: u32,
    presets: &'static [(&'static str, u32)],
    pos: Option<egui::Pos2>,
}

/// Bits von links nach rechts und oben nach unten, wie im GE das höchste zuerst.
fn bits() -> impl Iterator<Item = u32> {
    (0..32).rev()
}

impl MaskDialog {
    pub fn new(title: impl Into<String>, value: u32, usable: u32) -> Self {
        Self { title: title.into(), value: value & usable, usable, presets: &[], pos: None }
    }

    pub fn nav_mesh(value: u32) -> Self {
        Self { presets: NAV_MESH_PRESETS, ..Self::new(t!("Shape Build Nav Mesh Mask"), value, NAV_MESH_BITS) }
    }

    /// `None` solange offen, danach `Some(neuer Wert)` oder `Some(None)` bei Abbruch. Mit `names` stehen die
    /// Kollisions-Flags neben den Bits.
    pub fn show(&mut self, ctx: &egui::Context, names: Option<&CollisionFlags>, theme: &Theme) -> Option<Option<u32>> {
        let mut result = None;
        let mut pos = self.pos.take();
        let size = if names.is_some() { egui::vec2(916.0, 416.0) } else { egui::vec2(460.0, if self.presets.is_empty() { 310.0 } else { 345.0 }) } * (theme.font_size / 13.0).max(1.0);
        let (_, dismissed) = dialog(ctx, "bit-mask", &self.title.clone(), size, &mut pos, Kind::Modal { dim: false }, theme, |ui| {
            egui::Panel::bottom("bit-mask-footer").frame(bar(theme)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(t!("Remove all")).clicked() {
                        self.value = 0;
                    }
                    if ui.button(t!("Set all")).clicked() {
                        self.value = self.usable;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let size = egui::vec2(FOOTER_BUTTON, 0.0);
                        if ui.add(theme.primary_button("OK").min_size(size)).clicked() {
                            result = Some(Some(self.value));
                        }
                        if ui.add(egui::Button::new(t!("Cancel")).min_size(size)).clicked() {
                            result = Some(None);
                        }
                    });
                });
            });
            egui::Frame::new().inner_margin(14).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if !self.presets.is_empty() {
                    self.preset_row(ui);
                }
                match names {
                    Some(flags) => self.named_bits(ui, flags),
                    None => self.plain_bits(ui),
                }
                ui.add_space(4.0);
                self.numbers(ui);
            });
        });
        self.pos = pos;
        result.or(dismissed.then_some(None))
    }

    fn bit(&mut self, ui: &mut egui::Ui, bit: u32, label: String) -> egui::Response {
        let mut on = self.value & (1 << bit) != 0;
        let r = ui.add_enabled(self.usable & (1 << bit) != 0, egui::Checkbox::new(&mut on, label));
        if r.changed() {
            self.value ^= 1 << bit;
        }
        r
    }

    fn preset_row(&mut self, ui: &mut egui::Ui) {
        let current = self.presets.iter().find(|p| p.1 == self.value).map_or(t!("Custom"), |p| i18n::tr(p.0));
        form_row(ui, LABEL, t!("Template"), t!("The bits have no fixed meaning. A shape counts if it shares at least one bit with the mask in the create window."), |ui| {
            egui::ComboBox::from_id_salt("mask-preset").width(ui.available_width()).selected_text(current).show_ui(ui, |ui| {
                for &(label, value) in self.presets {
                    ui.selectable_value(&mut self.value, value, i18n::tr(label));
                }
            });
        });
    }

    fn plain_bits(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() / 8.0 - 4.0).floor();
        egui::Grid::new("mask-bits").num_columns(8).min_col_width(width).spacing([4.0, 8.0]).show(ui, |ui| {
            for bit in bits() {
                self.bit(ui, bit, bit.to_string());
                if bit % 8 == 0 {
                    ui.end_row();
                }
            }
        });
    }

    fn named_bits(&mut self, ui: &mut egui::Ui, flags: &CollisionFlags) {
        egui::Grid::new("mask-bits").num_columns(4).spacing([18.0, 4.0]).show(ui, |ui| {
            for row in 0..8 {
                for col in 0..4 {
                    let bit = col * 8 + row;
                    let r = self.bit(ui, bit, bit_label(flags, bit));
                    if let Some(f) = flags.flag(bit).filter(|f| !f.desc.is_empty()) {
                        r.on_hover_text(&f.desc);
                    }
                }
                ui.end_row();
            }
        });
    }

    fn numbers(&mut self, ui: &mut egui::Ui) {
        let v = self.value;
        for (label, text, radix) in [(t!("Bit Mask (Bin)"), format!("{v:032b}"), 2), (t!("Bit Mask (Hex)"), format!("{v:x}"), 16), (t!("Bit Mask (Dec)"), v.to_string(), 10)] {
            form_row(ui, LABEL, label, "", |ui| {
                let Some(new) = commit_edit(ui, ui.id().with(("mask-num", label, v)), &text, f32::INFINITY) else { return };
                let t = new.trim();
                match if radix == 16 { parse_hex_input(t) } else { u32::from_str_radix(t, radix).ok() } {
                    Some(n) => self.value = n & self.usable,
                    None => tracing::warn!("{}", t!("{label}: invalid: {t:?}")),
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_bits_are_dropped() {
        assert_eq!(MaskDialog::new("", 0xffff_ff05, NAV_MESH_BITS).value, 5);
        assert_eq!(MaskDialog::new("", u32::MAX, u32::MAX).value, u32::MAX);
    }

    #[test]
    fn highest_bit_first_like_ge() {
        let order: Vec<u32> = bits().collect();
        assert_eq!((order[0], order[7], order[31]), (31, 24, 0));
    }
}
