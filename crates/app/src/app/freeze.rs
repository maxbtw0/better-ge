//! Fenster „Freeze Transformations“ und die Wünsche aus dem Rechtsklickmenü des Scenegraphs.

use super::*;
use crate::dialog::{bar, dialog, Kind};
use crate::panels::scenegraph::Request;
use crate::panels::widgets::{group, Message, FOOTER_BUTTON};
use scene::freeze::FreezeOptions;

pub(super) struct Dialog {
    pub open: bool,
    options: FreezeOptions,
    message: Message,
    pos: Option<egui::Pos2>,
}

impl Default for Dialog {
    fn default() -> Self {
        let options = FreezeOptions { translation: false, rotation: true, scale: true, keep_instances: true };
        Self { open: false, options, message: Message::default(), pos: None }
    }
}

impl Dialog {
    fn apply(&mut self, map: &mut MapDocument) {
        let nodes = map.selection.nodes().to_vec();
        match map.freeze_transforms(&nodes, self.options) {
            Ok(r) => {
                let text = t!("Transformation of {} object(s) reset", r.frozen);
                if let Some(&(n, reason)) = r.skipped.first() {
                    let more = if r.skipped.len() > 1 { t!(" and {} more", r.skipped.len() - 1) } else { String::new() };
                    self.message.fail(t!("{text}. Skipped: “{}” ({reason}){more}", map.name(n)));
                } else {
                    self.message.ok(text);
                    self.open = false;
                }
            }
            Err(e) => self.message.fail(t!("Freeze transformations: {e}")),
        }
    }

    fn show(&mut self, ctx: &egui::Context, map: &mut MapDocument, theme: &crate::theme::Theme) {
        let (mut close, mut apply) = (false, false);
        let mut pos = self.pos.take();
        let size = egui::vec2(380.0, 292.0) * (theme.font_size / 13.0).max(1.0);
        let (_, dismissed) = dialog(ctx, "freeze-transform", t!("Freeze Transformations"), size, &mut pos, Kind::Floating, theme, |ui| {
            egui::Panel::bottom("freeze-transform-footer").frame(bar(theme)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let o = self.options;
                    let ready = !map.selection.is_empty() && (o.translation || o.rotation || o.scale) && !map.in_transaction();
                    let button = theme.primary_button(t!("Reset")).min_size(egui::vec2(FOOTER_BUTTON, 0.0));
                    apply = ui.add_enabled(ready, button).on_disabled_hover_text(t!("Select an object and check at least one part")).clicked();
                    close = ui.add(egui::Button::new(t!("Cancel")).min_size(egui::vec2(FOOTER_BUTTON, 0.0))).clicked();
                });
            });
            egui::Frame::new().inner_margin(10).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                group(ui, theme, t!("Reset"), |ui| {
                    ui.checkbox(&mut self.options.translation, t!("Position")).on_hover_text(t!("The origin moves to the origin of the parent object"));
                    ui.checkbox(&mut self.options.rotation, t!("Rotation"));
                    ui.checkbox(&mut self.options.scale, t!("Scale"));
                });
                ui.checkbox(&mut self.options.keep_instances, t!("Keep instances"))
                    .on_hover_text(t!("Selected objects with the same mesh and the same transformation keep sharing one mesh. Off: each gets its own. Unselected objects never change."));
                let count = map.selection.nodes().len();
                let (ok, text) = self.message.0.clone().unwrap_or((true, t!("{count} object(s) selected, the appearance stays the same")));
                ui.label(RichText::new(text).small().color(if ok { theme.text_weak.c() } else { theme.error.c() }));
            });
        });
        self.pos = pos;
        if apply {
            self.apply(map);
        }
        self.open &= !(close || dismissed);
    }
}

impl BetterGeApp {
    /// Nach den Panels aufrufen, wenn kein Dialog offen ist.
    pub(super) fn run_menu_request(&mut self, ctx: &egui::Context) {
        match self.panels.scenegraph.request.take() {
            Some(Request::Edit(edit)) => self.panels.edit_objects(ctx, edit),
            Some(Request::Freeze) => {
                self.freeze.message = Message::default();
                self.freeze.open = true;
            }
            Some(Request::CopyMaterial(n)) => self.start_material_copy(n),
            Some(Request::TransferAttributes(n)) => self.open_transfer(Some(n)),
            None => {}
        }
        if let (true, Some(o)) = (self.freeze.open, &mut self.panels.open) {
            self.freeze.show(ctx, &mut o.map, &self.panels.theme);
        }
    }
}
