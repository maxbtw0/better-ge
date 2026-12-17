//! Materialliste: alle Materialien der I3D mit Suche, Filtern, Benutzung und Aktionen für mehrere auf einmal.

use std::collections::BTreeSet;

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::material_replace::is_bare;
use scene::{MapDocument, Material};

use super::{elided, material_matches, objects, preseter, replace, row_background, shader_name, suggestion_text, MaterialState};
use crate::material_preview::Look;
use crate::panels::PanelRequest;
use crate::textures::{TexState, TextureManager};
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    /// Ohne Texturen (z. B. frisch aus Blender).
    Bare,
    Duplicate,
    Missing,
    Unused,
}

impl Filter {
    const ALL: [Filter; 5] = [Filter::All, Filter::Bare, Filter::Duplicate, Filter::Missing, Filter::Unused];

    fn label(self) -> &'static str {
        match self {
            Filter::All => "Alle",
            Filter::Bare => "Ohne Texturen",
            Filter::Duplicate => "Doppelt",
            Filter::Missing => "Textur fehlt",
            Filter::Unused => "Unbenutzt",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Filter::All => "Alle Materialien dieser I3D",
            Filter::Bare => "Materialien ohne eine einzige Textur",
            Filter::Duplicate => "Materialien mit genau denselben Eigenschaften (der Name zählt nicht)",
            Filter::Missing => "Mindestens eine Texturdatei wurde nicht gefunden",
            Filter::Unused => "Kein Objekt benutzt diese Materialien",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sort {
    /// Reihenfolge in der I3D.
    #[default]
    File,
    Name,
    Id,
    Shader,
    Objects,
}

#[derive(Default)]
pub struct ListState {
    search: String,
    filter: Filter,
    grid: bool,
    sort: Sort,
    descending: bool,
    /// Angehakte Materialien.
    pub checked: BTreeSet<u32>,
    /// Ziel für „Ersetzen durch“ (`None`: Vorschlag).
    target: Option<u32>,
    /// Gezeigte Datei eines anderen Dokuments gibt es nicht mehr: Auswahl beim Zurücksetzen verwerfen.
    active: Option<u32>,
}

impl ListState {
    /// Ansicht behalten, Auswahl einer anderen Datei verwerfen.
    pub fn keep_view(self) -> ListState {
        ListState { grid: self.grid, sort: self.sort, descending: self.descending, ..Default::default() }
    }
}

/// Name einer nicht gefundenen Textur.
fn missing_texture(map: &MapDocument, m: &Material, textures: Option<&TextureManager>) -> Option<String> {
    for t in &m.textures {
        let Some(f) = map.file(t.file_id) else { return Some(format!("fileId {} fehlt", t.file_id)) };
        let missing = [true, false].iter().any(|&srgb| matches!(textures.and_then(|x| x.get(&f.path, srgb)), Some(TexState::Missing(_))));
        if missing {
            let name = f.filename.rsplit(['/', '\\']).next().unwrap_or(&f.filename);
            return Some(format!("{name} fehlt"));
        }
    }
    None
}

impl MaterialState {
    fn in_filter(&self, map: &MapDocument, m: &Material, textures: Option<&TextureManager>, filter: Filter) -> bool {
        let id = m.material_id;
        match filter {
            Filter::All => true,
            Filter::Bare => m.textures.is_empty(),
            Filter::Duplicate => self.index.duplicates.contains_key(&id) || self.index.duplicates.values().any(|&v| v == id),
            Filter::Missing => missing_texture(map, m, textures).is_some(),
            Filter::Unused => self.index.users(id).is_empty(),
        }
    }

    /// Hinweis in der letzten Spalte.
    fn hint(&mut self, map: &MapDocument, m: &Material, textures: Option<&TextureManager>, theme: &Theme) -> Option<(String, egui::Color32)> {
        if let Some(missing) = missing_texture(map, m, textures) {
            return Some((missing, theme.error.c()));
        }
        if let Some(first) = self.index.duplicates.get(&m.material_id).and_then(|&d| map.material(d)) {
            return Some((format!("Gleich wie {} (ID {})", first.name, first.material_id), theme.warn.c()));
        }
        if self.index.users(m.material_id).is_empty() {
            return Some(("Nicht benutzt".into(), theme.text_weak.c()));
        }
        if is_bare(m) {
            return self.index.suggestion(map, m.material_id).map(|s| (suggestion_text(map, s), theme.accent_text()));
        }
        None
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut MaterialState, map: Option<&mut MapDocument>, textures: Option<&TextureManager>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let Some(map) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine I3D geladen").color(theme.text_weak.c()));
        return;
    };
    st.index.refresh(map);
    st.list.checked.retain(|&id| map.material(id).is_some());
    st.list.active = st.list.active.filter(|&id| map.material(id).is_some());

    toolbar(ui, st, map, textures, theme);
    ui.separator();
    let mut order: Vec<u32> = map
        .materials()
        .iter()
        .filter(|m| st.in_filter(map, m, textures, st.list.filter) && material_matches(map, m, &st.list.search))
        .map(|m| m.material_id)
        .collect();
    match st.list.sort {
        Sort::File => {}
        Sort::Name => order.sort_by_key(|&id| map.material(id).map(|m| m.name.to_lowercase())),
        Sort::Id => order.sort_unstable(),
        Sort::Shader => order.sort_by_key(|&id| map.material(id).map(|m| shader_name(map, m).to_lowercase())),
        Sort::Objects => order.sort_by_key(|&id| st.index.users(id).len()),
    }
    if st.list.descending {
        order.reverse();
    }

    let footer = ui.spacing().interact_size.y + 14.0;
    let height = (ui.available_height() - footer).max(60.0);
    ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
        ui.set_min_height(height);
        if order.is_empty() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Kein Material gefunden").color(theme.text_weak.c()));
                if ui.button("Filter zurücksetzen").clicked() {
                    st.list.search.clear();
                    st.list.filter = Filter::All;
                }
            });
        } else if st.list.grid {
            tiles(ui, st, map, &order, textures, theme, requests);
        } else {
            table(ui, st, map, &order, textures, theme, requests);
        }
    });
    ui.separator();
    footer_ui(ui, st, map, &order);
}

fn toolbar(ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, textures: Option<&TextureManager>, theme: &Theme) {
    ui.horizontal_wrapped(|ui| {
        ui.label(icons::MAGNIFYING_GLASS);
        ui.add(egui::TextEdit::singleline(&mut st.list.search).hint_text("Name, ID oder Shader").desired_width(170.0));
        for f in Filter::ALL {
            let n = map.materials().iter().filter(|m| st.in_filter(map, m, textures, f)).count();
            let on = st.list.filter == f;
            let color = match f {
                Filter::Missing if n > 0 => theme.error.c(),
                Filter::Duplicate if n > 0 => theme.warn.c(),
                _ => theme.text_weak.c(),
            };
            let mut job = egui::text::LayoutJob::default();
            let font = egui::TextStyle::Button.resolve(ui.style());
            job.append(f.label(), 0.0, egui::TextFormat::simple(font.clone(), if on { theme.text_strong.c() } else { theme.text.c() }));
            job.append(&n.to_string(), 6.0, egui::TextFormat::simple(font, color));
            if ui.add(egui::Button::selectable(on, job)).on_hover_text(f.help()).clicked() {
                st.list.filter = f;
            }
        }
        ui.add_space(6.0);
        if ui.add(egui::Button::selectable(!st.list.grid, icons::LIST_BULLETS)).on_hover_text("Liste").clicked() {
            st.list.grid = false;
        }
        if ui.add(egui::Button::selectable(st.list.grid, icons::SQUARES_FOUR)).on_hover_text("Kacheln").clicked() {
            st.list.grid = true;
        }
        if ui.button(format!("{} Mehrere ersetzen…", icons::ARROWS_MERGE)).on_hover_text("Materialien der Auswahl oder der ganzen I3D durch vorhandene ersetzen").clicked() {
            let source = if !st.list.checked.is_empty() {
                replace::Source::Checked(st.list.checked.iter().copied().collect())
            } else if map.selection.is_empty() {
                replace::Source::All
            } else {
                replace::Source::Selection
            };
            st.replace = Some(replace::ReplaceDialog::new(source));
        }
    });
}

/// Spaltenbreiten; bei wenig Platz fallen Shader, Texturen und Hinweis weg.
struct Columns {
    name: f32,
    id: f32,
    shader: f32,
    maps: f32,
    objects: f32,
    hint: f32,
}

const CHECK_W: f32 = 26.0;

impl Columns {
    fn new(width: f32) -> Columns {
        let (id, objects) = (48.0, 64.0);
        let maps = if width > 430.0 { 92.0 } else { 0.0 };
        let rest = (width - CHECK_W - id - objects - maps).max(80.0);
        if width > 640.0 {
            Columns { name: rest * 0.4, id, shader: rest * 0.24, maps, objects, hint: rest * 0.36 }
        } else {
            Columns { name: rest, id, shader: 0.0, maps, objects, hint: 0.0 }
        }
    }

    /// Linke Kanten in Reihenfolge Name, ID, Shader, Texturen, Objekte, Hinweis.
    fn lefts(&self, x: f32) -> [f32; 6] {
        let mut out = [x + CHECK_W; 6];
        for (i, w) in [self.name, self.id, self.shader, self.maps, self.objects].into_iter().enumerate() {
            out[i + 1] = out[i] + w;
        }
        out
    }
}

fn table(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, order: &[u32], textures: Option<&TextureManager>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let scroll_w = ui.spacing().scroll.allocated_width();
    let cols = Columns::new(ui.available_width() - scroll_w);
    let font = egui::TextStyle::Body.resolve(ui.style());

    // Kopfzeile: Klick sortiert (aufsteigend → absteigend → Dateireihenfolge)
    let (head, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.spacing().interact_size.y), egui::Sense::hover());
    let x = cols.lefts(head.left());
    let all_checked = order.iter().all(|id| st.list.checked.contains(id));
    let mut all = all_checked;
    let check = egui::Rect::from_min_size(head.min, egui::vec2(CHECK_W, head.height()));
    if ui.put(check, egui::Checkbox::without_text(&mut all)).on_hover_text("Alle gezeigten anhaken").clicked() {
        if all_checked {
            order.iter().for_each(|id| {
                st.list.checked.remove(id);
            });
        } else {
            st.list.checked.extend(order);
        }
    }
    let titles = [
        ("Material", Some(Sort::Name), x[0], cols.name),
        ("ID", Some(Sort::Id), x[1], cols.id),
        ("Shader", Some(Sort::Shader), x[2], cols.shader),
        ("Texturen", None, x[3], cols.maps),
        ("Objekte", Some(Sort::Objects), x[4], cols.objects),
        ("Hinweis", None, x[5], cols.hint),
    ];
    for (title, sort, left, width) in titles {
        if width <= 0.0 {
            continue;
        }
        let rect = egui::Rect::from_min_size(egui::pos2(left, head.top()), egui::vec2(width, head.height()));
        let active = sort.is_some() && sort == Some(st.list.sort);
        let arrow = if !active { "" } else if st.list.descending { icons::CARET_DOWN } else { icons::CARET_UP };
        let sense = if sort.is_some() { egui::Sense::click() } else { egui::Sense::hover() };
        let r = ui.interact(rect, ui.id().with(("material-head", title)), sense);
        let color = if active || (sort.is_some() && r.hovered()) { theme.text.c() } else { theme.text_weak.c() };
        ui.painter().text(egui::pos2(left + 4.0, rect.center().y), egui::Align2::LEFT_CENTER, format!("{title} {arrow}"), font.clone(), color);
        if let (true, Some(sort)) = (r.clicked(), sort) {
            (st.list.sort, st.list.descending) = match (active, st.list.descending) {
                (false, _) => (sort, false),
                (true, false) => (sort, true),
                (true, true) => (Sort::File, false),
            };
        }
    }

    let row_h = 27.0;
    ui.spacing_mut().item_spacing.y = 1.0;
    egui::ScrollArea::vertical().id_salt("material-list").auto_shrink([false, false]).show_rows(ui, row_h, order.len(), |ui, range| {
        for &id in &order[range] {
            let Some(m) = map.material(id).cloned() else { continue };
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
            row_background(ui, rect, &resp, st.list.active == Some(id), theme);
            let check = egui::Rect::from_min_size(rect.min, egui::vec2(CHECK_W, row_h));
            let mut on = st.list.checked.contains(&id);
            let label = format!("{} (ID {id})", m.name);
            if ui.put(check, egui::Checkbox::without_text(&mut on)).clicked() {
                toggle(st, id, on);
            }
            let x = cols.lefts(rect.left());
            let y = rect.center().y;
            let text = |ui: &egui::Ui, left: f32, width: f32, text: &str, color: egui::Color32| {
                if width > 8.0 && !text.is_empty() {
                    let g = elided(ui, text, &font, color, width - 8.0);
                    ui.painter().galley(egui::pos2(left + 4.0, y - g.size().y / 2.0), g, color);
                }
            };
            let ball = st.previews.ball(ui.ctx(), &Look::of(map, &m, textures));
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(ball, egui::Rect::from_center_size(egui::pos2(x[0] + 15.0, y), egui::vec2(23.0, 23.0)), uv, egui::Color32::WHITE);
            text(ui, x[0] + 28.0, cols.name - 28.0, &m.name, theme.text.c());
            text(ui, x[1], cols.id, &id.to_string(), theme.text_weak.c());
            let shader = shader_name(map, &m);
            let (shader, color) = if shader.is_empty() { ("Standard", theme.text_weak.c()) } else { (shader.as_str(), theme.text.c()) };
            text(ui, x[2], cols.shader, shader, color);
            if cols.maps > 0.0 {
                map_chips(ui, &m, egui::pos2(x[3] + 4.0, y), theme);
            }
            let users = st.index.users(id).len();
            text(ui, x[4], cols.objects, &users.to_string(), if users == 0 { theme.text_weak.c() } else { theme.text.c() });
            let hint = st.hint(map, &m, textures, theme);
            if let Some((h, color)) = &hint {
                text(ui, x[5], cols.hint, h, *color);
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, st.list.active == Some(id), &label));
            let resp = match hint.filter(|_| cols.hint == 0.0) {
                Some((h, _)) => resp.on_hover_text(format!("{label}\n{h}")),
                None => resp,
            };
            row_actions(st, map, &m, &resp, requests);
        }
    });
}

/// D N G E und Anzahl der Shader-Texturen.
fn map_chips(ui: &egui::Ui, m: &Material, mut at: egui::Pos2, theme: &Theme) {
    let small = egui::TextStyle::Small.resolve(ui.style());
    for (letter, on) in [("D", m.diffuse_file.is_some()), ("N", m.normal_file.is_some()), ("G", m.gloss_file.is_some())] {
        let rect = egui::Rect::from_min_size(egui::pos2(at.x, at.y - 8.5), egui::vec2(19.0, 17.0));
        if on {
            ui.painter().rect_filled(rect, 3.0, theme.widget_hover.c());
        } else {
            ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(1.0, theme.border.c()), egui::StrokeKind::Inside);
        }
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, small.clone(), if on { theme.text.c() } else { theme.text_weak.c() });
        at.x += 22.0;
    }
    if !m.custom_maps.is_empty() {
        ui.painter().text(egui::pos2(at.x + 1.0, at.y), egui::Align2::LEFT_CENTER, format!("+{}", m.custom_maps.len()), small, theme.text_weak.c());
    }
}

fn toggle(st: &mut MaterialState, id: u32, on: bool) {
    if on {
        st.list.checked.insert(id);
    } else {
        st.list.checked.remove(&id);
    }
}

/// Klick öffnet im Material-Fenster, Strg+Klick hakt an, Rechtsklick zeigt die Aktionen.
fn row_actions(st: &mut MaterialState, map: &mut MapDocument, m: &Material, resp: &egui::Response, requests: &mut Vec<PanelRequest>) {
    let id = m.material_id;
    if resp.clicked() {
        if resp.ctx.input(|i| i.modifiers.command) {
            let on = !st.list.checked.contains(&id);
            toggle(st, id, on);
        } else {
            st.list.active = Some(id);
            st.open(map, id);
            requests.push(PanelRequest::ShowMaterial { open: resp.double_clicked() });
        }
    }
    resp.context_menu(|ui| {
        let users = st.index.users(id).len();
        if ui.button(format!("{} Im Material-Fenster öffnen", icons::PALETTE)).clicked() {
            st.list.active = Some(id);
            st.open(map, id);
            requests.push(PanelRequest::ShowMaterial { open: true });
            ui.close();
        }
        if ui.add_enabled(users > 0, egui::Button::new(format!("{} {} auswählen", icons::CURSOR_CLICK, objects(users)))).clicked() {
            st.select_users(map, id);
            ui.close();
        }
        let target = super::selected_shape(map).filter(|(_, ids)| st.pinned.is_some() || ids.get(st.subset) != Some(&id));
        if let Some((node, ids)) = target {
            let subset = st.subset.min(ids.len() - 1);
            let text = if ids.len() > 1 { format!("{} (Material {subset})", map.name(node)) } else { map.name(node) };
            if ui.button(format!("{} Zuweisen an {text}", icons::PAINT_BUCKET)).clicked() {
                match map.replace_subset_material(node, subset, id, st.take_slots) {
                    Ok(()) => st.pinned = None,
                    Err(e) => tracing::error!("{e}"),
                }
                ui.close();
            }
        }
        ui.separator();
        if ui.button(format!("{} Ersetzen durch…", icons::ARROWS_MERGE)).clicked() {
            st.replace = Some(replace::ReplaceDialog::new(replace::Source::Checked(vec![id])));
            ui.close();
        }
        if ui.button(format!("{} Preset…", icons::LIGHTNING)).clicked() {
            st.preseter = Some(preseter::Preseter::new(vec![id], None));
            ui.close();
        }
        if ui.button(format!("{} Als eigenes Preset speichern", icons::BOOKMARK_SIMPLE)).clicked() {
            st.save_own(map, m);
            ui.close();
        }
        if ui.button(format!("{} Name kopieren", icons::COPY)).clicked() {
            ui.ctx().copy_text(m.name.clone());
            ui.close();
        }
        ui.separator();
        let delete = egui::Button::new(format!("{} Löschen", icons::TRASH));
        if ui.add_enabled(users == 0, delete).on_disabled_hover_text("Das Material wird benutzt. Ersetze es zuerst durch ein anderes.").clicked() {
            delete_unused(map, &[id]);
            ui.close();
        }
    });
}

fn tiles(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, order: &[u32], textures: Option<&TextureManager>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let gap = 5.0;
    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
    let width = ui.available_width() - ui.spacing().scroll.allocated_width();
    let per_row = ((width + gap) / (104.0 + gap)).floor().max(1.0) as usize;
    let size = egui::vec2((width - gap * (per_row - 1) as f32) / per_row as f32, 112.0);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    egui::ScrollArea::vertical().id_salt("material-tiles").auto_shrink([false, false]).show_rows(ui, size.y, order.len().div_ceil(per_row), |ui, range| {
        for row in range {
            ui.horizontal(|ui| {
                for &id in order.iter().skip(row * per_row).take(per_row) {
                    let Some(m) = map.material(id).cloned() else { continue };
                    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                    row_background(ui, rect, &resp, st.list.active == Some(id), theme);
                    let ball = st.previews.ball(ui.ctx(), &Look::of(map, &m, textures));
                    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                    let center = egui::pos2(rect.center().x, rect.top() + 38.0);
                    ui.painter().image(ball, egui::Rect::from_center_size(center, egui::vec2(60.0, 60.0)), uv, egui::Color32::WHITE);
                    let g = elided(ui, &m.name, &font, theme.text.c(), size.x - 8.0);
                    ui.painter().galley(egui::pos2(rect.center().x - g.size().x / 2.0, rect.top() + 72.0), g, theme.text.c());
                    let users = st.index.users(id).len();
                    ui.painter().text(egui::pos2(rect.center().x, rect.top() + 99.0), egui::Align2::CENTER_CENTER, format!("ID {id} · {users}×"), small.clone(), theme.text_weak.c());
                    let mut on = st.list.checked.contains(&id);
                    if (on || resp.hovered()) && ui.put(egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), egui::vec2(20.0, 20.0)), egui::Checkbox::without_text(&mut on)).clicked() {
                        toggle(st, id, on);
                    }
                    let hint = st.hint(map, &m, textures, theme).map_or(String::new(), |h| format!("\n{}", h.0));
                    let resp = resp.on_hover_text(format!("{} (ID {id})\n{}{hint}", m.name, objects(users)));
                    row_actions(st, map, &m, &resp, requests);
                }
            });
        }
    });
}

fn delete_unused(map: &mut MapDocument, ids: &[u32]) {
    match map.delete_unused_materials(ids) {
        Ok(()) if ids.len() == 1 => tracing::info!(success = true, "Material gelöscht (materialId {})", ids[0]),
        Ok(()) => tracing::info!(success = true, "{} Materialien gelöscht", ids.len()),
        Err(e) => tracing::error!("{e}"),
    }
}

/// Fertigste, meistbenutzte der angehakten Materialien als Ziel vorschlagen.
fn best_target(st: &MaterialState, map: &MapDocument) -> Option<u32> {
    st.list.checked.iter().copied().max_by_key(|&id| (map.material(id).is_some_and(|m| !is_bare(m)), st.index.users(id).len(), std::cmp::Reverse(id)))
}

fn footer_ui(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, shown: &[u32]) {
    ui.horizontal(|ui| {
        let checked: Vec<u32> = st.list.checked.iter().copied().collect();
        let label = |map: &MapDocument, id: u32| map.material(id).map_or_else(String::new, |m| format!("{} (ID {id})", m.name));
        let unused = |st: &MaterialState, ids: &[u32]| ids.iter().copied().filter(|&id| st.index.users(id).is_empty()).collect::<Vec<u32>>();
        if checked.is_empty() {
            match st.list.filter {
                Filter::Duplicate if !st.index.duplicates.is_empty() => {
                    let pairs: Vec<(u32, u32)> = st.index.duplicates.iter().map(|(&a, &b)| (a, b)).collect();
                    let text = format!("{} {} zusammenlegen", icons::ARROWS_MERGE, if pairs.len() == 1 { "1 doppeltes".into() } else { format!("{} doppelte", pairs.len()) });
                    if ui.button(text).on_hover_text("Die Objekte benutzen danach das jeweils erste gleiche Material, die übrigen werden gelöscht.").clicked() {
                        match map.replace_materials(&pairs, false) {
                            Ok(_) => tracing::info!(success = true, "{} doppelte Materialien zusammengelegt", pairs.len()),
                            Err(e) => tracing::error!("{e}"),
                        }
                    }
                }
                Filter::Unused if !shown.is_empty() => {
                    let ids = unused(st, shown);
                    if ui.button(format!("{} {} löschen", icons::TRASH, if ids.len() == 1 { "1 unbenutztes".into() } else { format!("{} unbenutzte", ids.len()) })).clicked() {
                        delete_unused(map, &ids);
                    }
                }
                _ => {
                    let text = match st.list.active {
                        Some(id) => format!("{} · {}", label(map, id), objects(st.index.users(id).len())),
                        None => format!("{} von {} Materialien", shown.len(), map.materials().len()),
                    };
                    ui.label(text);
                    if let Some(id) = st.list.active.filter(|&id| !st.index.users(id).is_empty()) {
                        if ui.button(format!("{} Objekte auswählen", icons::CURSOR_CLICK)).clicked() {
                            st.select_users(map, id);
                        }
                    }
                }
            }
            return;
        }
        ui.strong(format!("{} ausgewählt", checked.len()));
        if checked.len() > 1 {
            let target = st.list.target.filter(|t| checked.contains(t)).or_else(|| best_target(st, map)).unwrap_or(checked[0]);
            ui.label("Ersetzen durch");
            egui::ComboBox::from_id_salt("material-list-target").selected_text(label(map, target)).width(170.0).show_ui(ui, |ui| {
                for &id in &checked {
                    if ui.selectable_label(id == target, label(map, id)).clicked() {
                        st.list.target = Some(id);
                    }
                }
            });
            let hint = format!("Alle Objekte benutzen danach „{}“, die anderen angehakten Materialien werden gelöscht.", label(map, target));
            if ui.button(format!("{} Ersetzen", icons::ARROWS_MERGE)).on_hover_text(hint).clicked() {
                let pairs: Vec<(u32, u32)> = checked.iter().filter(|&&id| id != target).map(|&id| (id, target)).collect();
                match map.replace_materials(&pairs, st.take_slots) {
                    Ok(n) => {
                        tracing::info!(success = true, "{} durch „{}“ ersetzt, {n} Verweise umgestellt", if pairs.len() == 1 { "1 Material".into() } else { format!("{} Materialien", pairs.len()) }, label(map, target));
                        st.list.checked.clear();
                        st.list.active = Some(target);
                    }
                    Err(e) => tracing::error!("{e}"),
                }
            }
        }
        if ui.button(format!("{} Preset…", icons::LIGHTNING)).clicked() {
            st.preseter = Some(preseter::Preseter::new(checked.clone(), None));
        }
        let free = unused(st, &checked);
        if !free.is_empty() && ui.button(format!("{} {} unbenutzte löschen", icons::TRASH, free.len())).clicked() {
            delete_unused(map, &free);
        }
        if ui.button("Auswahl aufheben").clicked() {
            st.list.checked.clear();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::doc;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files><File fileId="1" filename="a.png"/></Files>
  <Materials>
    <Material name="Wood" materialId="1"><Texture fileId="1"/></Material>
    <Material name="wood" materialId="2" diffuseColor="1 1 1 1"/>
    <Material name="copy" materialId="3"><Texture fileId="1"/></Material>
    <Material name="broken" materialId="4"><Texture fileId="9"/></Material>
    <Material name="lamp" materialId="5" diffuseColor="1 1 1 1"/>
  </Materials>
  <Scene>
    <Shape name="a" materialIds="1,2" nodeId="1"/>
    <Shape name="b" materialIds="3,3,5" nodeId="2"/>
  </Scene>
</i3D>"#;

    #[test]
    fn filters_and_hints() {
        let map = doc(XML);
        let mut st = MaterialState::default();
        st.index.refresh(&map);
        let ids = |st: &MaterialState, f| map.materials().iter().filter(|m| st.in_filter(&map, m, None, f)).map(|m| m.material_id).collect::<Vec<_>>();
        assert_eq!(ids(&st, Filter::All), [1, 2, 3, 4, 5]);
        assert_eq!(ids(&st, Filter::Bare), [2, 5]);
        assert_eq!(ids(&st, Filter::Duplicate), [1, 3], "beide der Gruppe, leere zählen nicht");
        assert_eq!(ids(&st, Filter::Missing), [4]);
        assert_eq!(ids(&st, Filter::Unused), [4]);
        let theme = Theme::default();
        let mut hint = |id: u32| st.hint(&map, map.material(id).unwrap(), None, &theme).map(|h| h.0);
        assert_eq!(hint(1), None);
        assert_eq!(hint(2).as_deref(), Some("Passt zu Wood"));
        assert_eq!(hint(3).as_deref(), Some("Gleich wie Wood (ID 1)"));
        assert_eq!(hint(4).as_deref(), Some("fileId 9 fehlt"));
        st.list.checked = [1, 2].into();
        assert_eq!(best_target(&st, &map), Some(1), "das fertige Material");
    }
}
