//! Dialog „Mehrere Materialien ersetzen“: links die Materialien, rechts das Ziel für das gewählte. Nichts hängt am
//! Import; der Dialog öffnet sich nur auf Wunsch.

use std::collections::HashSet;

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::material_replace::{is_bare, NameMatch, Suggestion};
use scene::{MapDocument, Material};

use super::{elided, material_matches, objects, row_background, MaterialState, Row};
use crate::material_preview::Look;
use crate::textures::TextureManager;
use crate::theme::Theme;
use crate::window_drag::drag_window;

/// Welche Materialien ersetzt werden sollen.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Ausgewählte Objekte mit allem darunter.
    Selection,
    /// In der Liste angehakte.
    Checked(Vec<u32>),
    All,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    /// Vorschlag vorhanden, aber noch nicht entschieden.
    Open,
    Keep,
    Into(u32),
}

struct Entry {
    id: u32,
    choice: Choice,
    suggestion: Option<Suggestion>,
}

pub struct ReplaceDialog {
    source: Source,
    checked: Option<Vec<u32>>,
    entries: Option<Vec<Entry>>,
    current: usize,
    search: String,
    error: Option<String>,
    pos: Option<egui::Pos2>,
}

/// Materialien der Auswahl (samt Unterbaum) in Reihenfolge der Objekte.
fn selected_materials(map: &MapDocument) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &root in map.selection.nodes().iter().filter(|&&n| map.is_node(n)) {
        for &n in map.subtree(root) {
            let Some(list) = map.document().get_raw(n, "materialIds") else { continue };
            out.extend(list.split(',').filter_map(|t| t.trim().parse().ok()).filter(|&id| map.material(id).is_some() && seen.insert(id)));
        }
    }
    out
}

impl ReplaceDialog {
    pub fn new(source: Source) -> ReplaceDialog {
        let checked = if let Source::Checked(ids) = &source { Some(ids.clone()) } else { None };
        ReplaceDialog { source, checked, entries: None, current: 0, search: String::new(), error: None, pos: None }
    }

    /// Einträge zur Quelle. Eindeutige Namen sind nur bei leeren oder ohnehin gleichen Materialien vorausgewählt, damit
    /// fertige Materialien nie ungefragt verloren gehen.
    fn build(&mut self, map: &MapDocument, st: &MaterialState) {
        let ids: Vec<u32> = match &self.source {
            Source::Selection => selected_materials(map),
            Source::Checked(ids) => ids.iter().copied().filter(|&id| map.material(id).is_some()).collect(),
            Source::All => map.materials().iter().map(|m| m.material_id).collect(),
        };
        self.current = 0;
        self.error = None;
        let mut entries: Vec<Entry> = ids
            .into_iter()
            .map(|id| {
                let m = map.material(id).expect("vorhanden");
                // ähnliche Namen sind nur für leere Materialien ein brauchbarer Hinweis
                let suggestion = map.suggest_replacement(id, &HashSet::new()).filter(|s| is_bare(m) || s.kind != NameMatch::Similar);
                let certain = suggestion.as_ref().and_then(Suggestion::certain);
                let choice = match certain {
                    Some(to) if is_bare(m) || st.index.duplicates.get(&id) == Some(&to) => Choice::Into(to),
                    _ if suggestion.is_some() && is_bare(m) => Choice::Open,
                    _ => Choice::Keep,
                };
                Entry { id, choice, suggestion }
            })
            .collect();
        // was zu entscheiden ist, steht oben; fertige Materialien ohne Gegenstück unten
        entries.sort_by_key(|e| (e.choice == Choice::Keep, e.suggestion.is_none()));
        self.entries = Some(entries);
    }

    fn pairs(&self) -> Vec<(u32, u32)> {
        self.entries.iter().flatten().filter_map(|e| if let Choice::Into(to) = e.choice { Some((e.id, to)) } else { None }).collect()
    }

    /// Zeichnet den Dialog; `false`, wenn er geschlossen wird.
    pub fn show(&mut self, ctx: &egui::Context, st: &mut MaterialState, map: &mut MapDocument, textures: Option<&TextureManager>, theme: &Theme) -> bool {
        if self.entries.is_none() {
            self.build(map, st);
        }
        let mut apply = false;
        let mut cancel = false;
        let size = egui::vec2(1080.0, 620.0);
        let mut pos = self.pos;
        let (_, close) = dialog(ctx, "material-replace", "Mehrere Materialien ersetzen", size, &mut pos, true, theme, |ui| {
            egui::Panel::bottom("replace-footer").frame(bar(theme)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut st.take_slots, "Slot-Namen übernehmen")
                        .on_hover_text("Die ersetzten Subsets bekommen den Material-Slot-Namen des neuen Materials, wenn es einen hat.");
                    if let Some(e) = &self.error {
                        ui.colored_label(theme.error.c(), e);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let n = self.pairs().len();
                        let text = if n == 1 { "1 Material ersetzen".to_string() } else { format!("{n} Materialien ersetzen") };
                        apply = ui.add_enabled(n > 0, theme.primary_button(text)).clicked();
                        cancel = ui.button("Abbrechen").clicked();
                        let open = self.entries.iter().flatten().filter(|e| e.choice == Choice::Open).count();
                        if open > 0 {
                            ui.label(RichText::new(format!("{open} offen")).color(theme.warn.c()));
                        }
                    });
                });
            });
            let side = egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(12);
            egui::Panel::right("replace-target").exact_size(320.0).resizable(false).frame(side).show(ui, |ui| self.target(ui, st, map, textures, theme));
            egui::CentralPanel::no_frame().frame(egui::Frame::new().inner_margin(12)).show(ui, |ui| self.rows(ui, st, map, textures, theme));
        });
        self.pos = pos;
        if apply {
            let pairs = self.pairs();
            match map.replace_materials(&pairs, st.take_slots) {
                Ok(n) => {
                    let text = if pairs.len() == 1 { "1 Material ersetzt".to_string() } else { format!("{} Materialien ersetzt", pairs.len()) };
                    tracing::info!(success = true, "{text}, {n} Verweise umgestellt");
                    st.note = Some((map.revision(), text));
                    st.list.checked.clear();
                    return false;
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        !(cancel || close)
    }

    fn rows(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, textures: Option<&TextureManager>, theme: &Theme) {
        ui.horizontal(|ui| {
            ui.label("Materialien von");
            let label = |s: &Source| match s {
                Source::Selection => "Auswahl im Scenegraph",
                Source::Checked(_) => "Angehakt in der Liste",
                Source::All => "Ganze I3D",
            };
            let mut options = vec![Source::Selection, Source::All];
            options.extend(self.checked.clone().map(Source::Checked));
            egui::ComboBox::from_id_salt("replace-source").selected_text(label(&self.source)).width(180.0).show_ui(ui, |ui| {
                for o in options {
                    if ui.selectable_label(o == self.source, label(&o)).clicked() && o != self.source {
                        self.source = o;
                        self.entries = None;
                    }
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Nichts ersetzen").clicked() {
                    self.entries.iter_mut().flatten().for_each(|e| e.choice = Choice::Keep);
                }
                if ui.button(format!("{} Alle Vorschläge annehmen", icons::CHECK)).on_hover_text("Gilt für offene Materialien mit genau einem Vorschlag").clicked() {
                    for e in self.entries.iter_mut().flatten().filter(|e| e.choice == Choice::Open) {
                        if let Some([one]) = e.suggestion.as_ref().map(|s| s.materials.as_slice()) {
                            e.choice = Choice::Into(*one);
                        }
                    }
                }
            });
        });
        if self.entries.is_none() {
            self.build(map, st);
        }
        ui.add_space(4.0);
        let entries = self.entries.as_mut().expect("aufgebaut");
        if entries.is_empty() {
            ui.label(RichText::new("Hier gibt es keine Materialien. Wähle ein Objekt im Scenegraph oder „Ganze I3D“.").color(theme.text_weak.c()));
            return;
        }
        let row_h = 36.0;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = ui.available_width() - ui.spacing().scroll.allocated_width();
        let cols = [0.0, width * 0.34, width * 0.69, width - 58.0];
        let (head, _) = ui.allocate_exact_size(egui::vec2(width, 20.0), egui::Sense::hover());
        for (x, t) in cols.iter().zip(["Jetzt", "Ersetzen durch", "Vorschlag", "Objekte"]) {
            ui.painter().text(egui::pos2(head.left() + x + 6.0, head.center().y), egui::Align2::LEFT_CENTER, t, font.clone(), theme.text_weak.c());
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        let current = &mut self.current;
        egui::ScrollArea::vertical().id_salt("replace-rows").auto_shrink([false, false]).show_rows(ui, row_h, entries.len(), |ui, range| {
            for i in range {
                let e = &mut entries[i];
                let Some(m) = map.material(e.id) else { continue };
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
                row_background(ui, rect, &resp, i == *current, theme);
                let y = rect.center().y;
                let text = |ui: &egui::Ui, x: f32, w: f32, t: &str, c: egui::Color32| {
                    let g = elided(ui, t, &font, c, w);
                    ui.painter().galley(egui::pos2(rect.left() + x, y - g.size().y / 2.0), g, c);
                };
                let mut ball = |ui: &egui::Ui, x: f32, m: &Material| {
                    let id = st.previews.ball(ui.ctx(), &Look::of(map, m, textures));
                    ui.painter().image(id, egui::Rect::from_center_size(egui::pos2(rect.left() + x, y), egui::vec2(27.0, 27.0)), uv, egui::Color32::WHITE);
                };
                ball(ui, 20.0, m);
                text(ui, 40.0, cols[1] - 46.0, &m.name, theme.text.c());
                text(ui, cols[1], 16.0, icons::ARROW_RIGHT, theme.text_weak.c());
                let x = cols[1] + 22.0;
                let w = cols[2] - x - 8.0;
                match e.choice {
                    Choice::Into(to) => {
                        if let Some(t) = map.material(to) {
                            ball(ui, x + 14.0, t);
                            text(ui, x + 34.0, w - 34.0, &format!("{} (ID {to})", t.name), theme.text_strong.c());
                        }
                    }
                    Choice::Open => text(ui, x, w, "Bitte wählen", theme.warn.c()),
                    Choice::Keep => text(ui, x, w, "Nicht ersetzen", theme.text_weak.c()),
                }
                let mut accept = false;
                let single = e.suggestion.as_ref().and_then(|s| if let [one] = s.materials[..] { Some(one) } else { None });
                if let Some(s) = &e.suggestion {
                    let waiting = e.choice != single.map_or(Choice::Open, Choice::Into) && single.is_some();
                    let button_w = if waiting { 96.0 } else { 0.0 };
                    let (t, c) = describe(map, s, theme);
                    text(ui, cols[2], cols[3] - cols[2] - button_w - 8.0, &t, c);
                    if waiting {
                        let r = egui::Rect::from_min_size(egui::pos2(rect.left() + cols[3] - button_w, y - 12.0), egui::vec2(button_w - 8.0, 24.0));
                        accept = ui.put(r, egui::Button::new("Annehmen")).clicked();
                    }
                } else {
                    text(ui, cols[2], cols[3] - cols[2] - 8.0, "Kein Gegenstück", theme.text_weak.c());
                }
                text(ui, cols[3] + 6.0, 50.0, &st.index.users(e.id).len().to_string(), theme.text.c());
                if let (true, Some(one)) = (accept, single) {
                    e.choice = Choice::Into(one);
                }
                if resp.clicked() || accept {
                    *current = i;
                    self.search.clear();
                }
            }
        });
    }

    /// Ziel für das gewählte Material.
    fn target(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, textures: Option<&TextureManager>, theme: &Theme) {
        let Some(e) = self.entries.as_mut().and_then(|v| v.get_mut(self.current)) else { return };
        let Some(m) = map.material(e.id) else { return };
        ui.add(egui::Label::new(RichText::new(format!("{} ersetzen durch", m.name)).strong()).truncate());
        let into = if let Choice::Into(to) = e.choice { map.material(to) } else { None };
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - 190.0).max(0.0) / 2.0);
            st.previews.show(ui, map, m, textures, 64.0);
            ui.label(RichText::new(icons::ARROW_RIGHT).size(18.0).color(theme.text_weak.c()));
            st.previews.show(ui, map, into.unwrap_or(m), textures, 84.0);
        });
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Vorhandenes Material, ID oder Shader").desired_width(f32::INFINITY));
        let info = match into {
            Some(t) => format!(
                "{} danach „{}“ mit ID {}, samt Texturen, Shader und Parametern. „{}“ wird gelöscht.",
                match st.index.users(e.id).len() {
                    1 => "1 Objekt benutzt".to_string(),
                    n => format!("{n} Objekte benutzen"),
                },
                t.name,
                t.material_id,
                m.name
            ),
            None => format!("„{}“ bleibt mit ID {} bestehen.", m.name, m.material_id),
        };
        let hits = |id: u32| e.suggestion.as_ref().is_some_and(|s| s.materials.contains(&id));
        let mut choices: Vec<&Material> = map.materials().iter().filter(|x| x.material_id != e.id && material_matches(map, x, &self.search)).collect();
        choices.sort_by_key(|x| (!hits(x.material_id), is_bare(x)));
        let row_h = 28.0;
        let height = (ui.available_height() - 62.0).max(60.0);
        let mut pick = None;
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            ui.spacing_mut().item_spacing.y = 1.0;
            if ui.selectable_label(!matches!(e.choice, Choice::Into(_)), "Nicht ersetzen").clicked() {
                pick = Some(Choice::Keep);
            }
            egui::ScrollArea::vertical().id_salt(("replace-choices", e.id)).auto_shrink([false, false]).show_rows(ui, row_h, choices.len(), |ui, range| {
                for x in &choices[range] {
                    let id = x.material_id;
                    let note = if hits(id) { ("Vorschlag".to_string(), theme.success.c()) } else { (objects(st.index.users(id).len()), theme.text_weak.c()) };
                    let row = Row { m: x, selected: e.choice == Choice::Into(id), lead: None, note: Some(note) };
                    if row.show(ui, &mut st.previews, map, textures, theme, row_h).clicked() {
                        pick = Some(Choice::Into(id));
                    }
                }
            });
        });
        ui.add(egui::Label::new(RichText::new(info).small().color(theme.text_weak.c())).wrap());
        if let Some(c) = pick {
            e.choice = c;
            self.error = None;
        }
    }
}

fn describe(map: &MapDocument, s: &Suggestion, theme: &Theme) -> (String, egui::Color32) {
    if s.materials.len() > 1 {
        let what = if s.kind == NameMatch::Similar { "ähnliche Namen" } else { "mit diesem Namen" };
        return (format!("{} {what}", s.materials.len()), theme.warn.c());
    }
    match s.kind {
        NameMatch::Same => ("Gleicher Name".into(), theme.success.c()),
        NameMatch::SameStem => ("Gleicher Name ohne Zusatz".into(), theme.success.c()),
        NameMatch::Similar => (format!("{}?", s.materials.first().and_then(|&id| map.material(id)).map_or("", |m| &m.name)), theme.warn.c()),
    }
}

/// Fußleiste eines Dialogs.
pub fn bar(theme: &Theme) -> egui::Frame {
    egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(egui::Margin::symmetric(14, 10))
}

/// Verschiebbarer modaler Dialog mit Titelleiste. `dim`: Hintergrund abdunkeln. Liefert den Inhalt und ob er über X
/// oder Escape geschlossen werden soll (ein Klick daneben schließt nicht).
#[allow(clippy::too_many_arguments)]
pub fn dialog<R>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    size: egui::Vec2,
    pos: &mut Option<egui::Pos2>,
    dim: bool,
    theme: &Theme,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    let id = egui::Id::new(id);
    let screen = ctx.content_rect();
    let size = size.min(screen.size() - egui::vec2(24.0, 24.0)).max(egui::vec2(320.0, 240.0));
    let title_bar = id.with("title-bar");
    drag_window(ctx, title_bar, id, size, pos);
    let mut area = egui::Modal::default_area(id);
    if let Some(p) = pos {
        // die Position begrenzt `drag_window`
        area = egui::Area::new(id).kind(egui::UiKind::Modal).order(egui::Order::Foreground).sense(egui::Sense::hover()).constrain(false).current_pos(*p);
    }
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::ZERO).fill(theme.bg_panel.c());
    let backdrop = if dim { egui::Color32::from_black_alpha(100) } else { egui::Color32::TRANSPARENT };
    let modal = egui::Modal::new(id).area(area).frame(frame).backdrop_color(backdrop).show(ctx, |ui| {
        ui.set_min_size(size);
        ui.set_max_size(size);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.style_mut().interaction.selectable_labels = false;
        let (bar, _) = ui.allocate_exact_size(egui::vec2(size.x, 38.0), egui::Sense::hover());
        ui.interact(bar, title_bar, egui::Sense::drag());
        ui.painter().text(egui::pos2(bar.left() + 14.0, bar.center().y), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(theme.font_size + 2.0), theme.text_strong.c());
        let x = egui::Rect::from_center_size(egui::pos2(bar.right() - 22.0, bar.center().y), egui::vec2(26.0, 24.0));
        let close = ui.put(x, egui::Button::new(icons::X).frame(false)).on_hover_text("Schließen").clicked();
        ui.painter().hline(bar.x_range(), bar.bottom(), egui::Stroke::new(1.0, theme.border.c()));
        let body = egui::Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() + 1.0), bar.min + size);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        inner.set_clip_rect(body.intersect(ui.clip_rect()));
        let r = content(&mut inner);
        ui.allocate_rect(body, egui::Sense::hover());
        (r, close)
    });
    let esc = modal.is_top_modal && !modal.any_popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let (r, close) = modal.inner;
    (r, close || esc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::doc;

    /// Fensterposition je Frame, während die Maus die Titelleiste entlang `path` zieht.
    fn drag_dialog(start: Option<egui::Pos2>, path: &[egui::Vec2]) -> Vec<egui::Vec2> {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut pos = start;
        let mut frame = |events: Vec<egui::Event>| {
            let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 950.0))), events, ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(1.25);
            let _ = ctx.run_ui(input, |ui| {
                dialog(ui.ctx(), "drag-test", "Titel", egui::vec2(600.0, 400.0), &mut pos, true, &theme, |_| ());
            });
            ctx.memory(|m| m.area_rect(egui::Id::new("drag-test"))).unwrap().min
        };
        let event = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for _ in 0..3 {
            frame(vec![]);
        }
        let origin = frame(vec![]);
        let grab = origin + egui::vec2(120.0, 15.0);
        frame(vec![egui::Event::PointerMoved(grab)]);
        frame(vec![event(grab, true)]);
        let out = path.iter().map(|&d| frame(vec![egui::Event::PointerMoved(grab + d)]) - origin).collect();
        frame(vec![event(grab + *path.last().unwrap(), false)]);
        out
    }

    #[test]
    fn dialog_follows_the_mouse_exactly_in_every_direction() {
        // langsame Bewegung bei hoher Bildrate: Bruchteile von Punkten pro Frame, hin und zurück
        let there = |dir: egui::Vec2| (1..=200).map(move |i| dir * i as f32 * 0.37).collect::<Vec<_>>();
        for start in [None, Some(egui::pos2(400.0, 260.0))] {
            for dir in [egui::vec2(1.0, 0.0), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0), egui::vec2(0.0, -1.0), egui::vec2(-0.7, 0.4)] {
                let mut path = there(dir);
                path.extend(there(dir).into_iter().rev());
                path.push(egui::Vec2::ZERO);
                // ab dem Überschreiten der Klickschwelle klebt das Fenster ohne Verzug an der Maus
                for (i, (mouse, window)) in path.iter().zip(drag_dialog(start, &path)).enumerate().skip(25) {
                    assert!((*mouse - window).length() < 1.2, "{start:?} {dir:?} Frame {i}: Maus {mouse:?}, Fenster {window:?}");
                }
            }
        }
    }

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files><File fileId="1" filename="a.png"/></Files>
  <Materials>
    <Material name="Wood" materialId="1"><Texture fileId="1"/></Material>
    <Material name="Concrete" materialId="2"><Texture fileId="1"/><CustomParameter name="a" value="1"/></Material>
    <Material name="RoofMetal" materialId="3"><Texture fileId="1"/><CustomParameter name="a" value="2"/></Material>
    <Material name="wood" materialId="4"/>
    <Material name="concrete.001" materialId="5"/>
    <Material name="roof" materialId="6"/>
    <Material name="lamp" materialId="7"/>
    <Material name="wood" materialId="8"><Texture fileId="1"/><CustomParameter name="a" value="3"/></Material>
  </Materials>
  <Scene>
    <Shape name="old" materialIds="1,2,3" nodeId="1"/>
    <TransformGroup name="anbau" nodeId="2">
      <Shape name="walls" materialIds="4,5" nodeId="3"/>
      <Shape name="top" materialIds="6,7,5" nodeId="4"/>
    </TransformGroup>
  </Scene>
</i3D>"#;

    fn choices(d: &ReplaceDialog) -> Vec<(u32, Choice)> {
        d.entries.iter().flatten().map(|e| (e.id, e.choice)).collect()
    }

    #[test]
    fn selection_covers_the_subtree_and_preselects_clear_names() {
        let mut map = doc(XML.replace(r#"<Material name="wood" materialId="8">"#, r#"<Material name="other" materialId="8">"#).as_str());
        let mut st = MaterialState::default();
        st.index.refresh(&map);
        map.selection.set([map.find_by_name("anbau").unwrap()]);
        let mut d = ReplaceDialog::new(Source::Selection);
        d.build(&map, &st);
        assert_eq!(choices(&d), [(4, Choice::Into(1)), (5, Choice::Into(2)), (6, Choice::Open), (7, Choice::Keep)]);
        map.replace_materials(&d.pairs(), true).unwrap();
        assert_eq!(map.attr(map.find_by_name("walls").unwrap(), "materialIds").as_deref(), Some("1,2"));
        assert_eq!(map.attr(map.find_by_name("top").unwrap(), "materialIds").as_deref(), Some("6,7,2"));
        assert!(map.undo());
        assert!(!map.can_undo());
    }

    #[test]
    fn finished_materials_are_never_preselected() {
        let map = doc(XML);
        let mut st = MaterialState::default();
        st.index.refresh(&map);
        let mut d = ReplaceDialog::new(Source::All);
        d.build(&map, &st);
        let c = choices(&d);
        assert_eq!(c[0], (4, Choice::Open), "zwei fertige „wood“: selbst wählen");
        assert_eq!((c[1], c[2]), ((5, Choice::Into(2)), (6, Choice::Open)), "Entscheidungen stehen oben");
        for id in [1, 2, 3, 8] {
            assert!(c.contains(&(id, Choice::Keep)), "{id} ist fertig");
        }
    }
}
