//! Verschieben eigener modaler Fenster (Einstellungen, Preseter, Materialien ersetzen).

use eframe::egui;

/// Zieht ein Fenster an seiner Titelleiste: Startposition plus gesamter Mausweg. Schrittweises Addieren würde mit
/// Fensterrand und Pixelrundung jeden Frame etwas verlieren oder gewinnen. Wird vor dem Zeichnen aufgerufen, damit das
/// Fenster im selben Frame folgt.
pub fn drag_window(ctx: &egui::Context, title_bar: egui::Id, area: egui::Id, size: egui::Vec2, pos: &mut Option<egui::Pos2>) {
    let start_id = title_bar.with("start");
    let Some(total) = ctx.read_response(title_bar).filter(|r| r.dragged()).and_then(|r| r.total_drag_delta()) else {
        ctx.data_mut(|d| d.remove::<egui::Pos2>(start_id));
        return;
    };
    let Some(current) = ctx.memory(|m| m.area_rect(area)).map(|r| r.min).or(*pos) else { return };
    let start = ctx.data_mut(|d| *d.get_temp_mut_or(start_id, current));
    // ein Stück der Titelleiste bleibt immer erreichbar
    let screen = ctx.content_rect();
    let p = start + total;
    *pos = Some(egui::pos2(p.x.clamp(screen.left() + 120.0 - size.x, screen.right() - 120.0), p.y.clamp(screen.top(), screen.bottom() - 38.0)));
}
