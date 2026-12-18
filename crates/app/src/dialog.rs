//! Gemeinsamer Fensterrahmen für Editor-Dialoge.
use crate::theme::Theme;
use crate::window_drag::drag_window;
use eframe::egui;
use egui_phosphor::regular as icons;

/// Fußleiste eines Dialogs.
pub fn bar(theme: &Theme) -> egui::Frame {
    egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(14, 10))
}

pub enum Kind {
    Modal { dim: bool },
    Floating,
}

/// Verschiebbarer Dialog mit Titelleiste. Liefert den Inhalt und ob er über X
/// oder Escape geschlossen werden soll (ein Klick daneben schließt nicht).
#[allow(clippy::too_many_arguments)]
pub fn dialog<R: Default>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    size: egui::Vec2,
    pos: &mut Option<egui::Pos2>,
    kind: Kind,
    theme: &Theme,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    let id = egui::Id::new(id);
    let screen = ctx.content_rect();
    let size = size.min(screen.size() - egui::vec2(24.0, 24.0)).max(egui::vec2(320.0, 240.0));
    let title_bar = id.with("title-bar");
    let floating = matches!(kind, Kind::Floating);
    let actual_size = if floating {
        ctx.memory(|m| m.area_rect(id)).map_or(size, |rect| rect.size())
    } else {
        size
    };
    drag_window(ctx, title_bar, id, actual_size, pos);
    let frame = egui::Frame::window(&ctx.global_style())
        .inner_margin(egui::Margin::ZERO)
        .fill(theme.bg_panel.c());
    let draw = |ui: &mut egui::Ui| {
        let size = if floating { ui.available_size() } else { size };
        ui.set_min_size(size);
        ui.set_max_size(size);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.style_mut().interaction.selectable_labels = false;
        let (bar, _) = ui.allocate_exact_size(egui::vec2(size.x, 38.0), egui::Sense::hover());
        ui.interact(bar, title_bar, egui::Sense::drag());
        ui.painter().text(
            egui::pos2(bar.left() + 14.0, bar.center().y),
            egui::Align2::LEFT_CENTER,
            title,
            egui::FontId::proportional(theme.font_size + 2.0),
            theme.text_strong.c(),
        );
        let x = egui::Rect::from_center_size(egui::pos2(bar.right() - 22.0, bar.center().y), egui::vec2(26.0, 24.0));
        let close = ui.put(x, egui::Button::new(icons::X).frame(false)).on_hover_text("Schließen").clicked();
        ui.painter().hline(bar.x_range(), bar.bottom(), egui::Stroke::new(1.0, theme.border.c()));
        let body = egui::Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() + 1.0), bar.min + size);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        inner.set_clip_rect(body.intersect(ui.clip_rect()));
        let r = content(&mut inner);
        ui.allocate_rect(body, egui::Sense::hover());
        (r, close)
    };
    let ((r, close), can_escape) = match kind {
        Kind::Modal { dim } => {
            let mut area = egui::Modal::default_area(id);
            if let Some(p) = pos {
                area = egui::Area::new(id)
                    .kind(egui::UiKind::Modal)
                    .order(egui::Order::Foreground)
                    .sense(egui::Sense::hover())
                    .constrain(false)
                    .current_pos(*p);
            }
            let backdrop = if dim {
                egui::Color32::from_black_alpha(100)
            } else {
                egui::Color32::TRANSPARENT
            };
            let modal = egui::Modal::new(id).area(area).frame(frame).backdrop_color(backdrop).show(ctx, draw);
            (modal.inner, modal.is_top_modal && !modal.any_popup_open)
        }
        Kind::Floating => {
            // Der Szenenbaum bleibt für die Auswahl von Suchobjekt und Vorlage erreichbar.
            let mut window = egui::Window::new(title)
                .id(id)
                .title_bar(false)
                .collapsible(false)
                .frame(frame)
                .default_pos(screen.center() - size * 0.5)
                .default_size(size)
                .min_size(egui::vec2(340.0, 220.0))
                .resizable(true);
            // Nur beim Ziehen vorgeben, sonst bestimmt egui die Position beim Skalieren am linken/oberen Rand.
            if let Some(origin) = pos.take() {
                window = window.current_pos(origin);
            }
            let result = window.show(ctx, draw).and_then(|response| response.inner).unwrap_or_default();
            (result, !egui::Popup::is_any_open(ctx) && !ctx.egui_wants_keyboard_input())
        }
    };
    let esc = can_escape && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    (r, close || esc)
}
