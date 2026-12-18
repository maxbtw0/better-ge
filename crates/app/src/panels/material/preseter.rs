//! Preseter: GIANTS-Vorlagen, Brand Colors und eigene Presets mit Vorher/Nachher und Vorschau im Viewport.
//!
//! Vorschau: Die Auswahl steht in einer offenen Transaktion. Jede neue Auswahl nimmt sie zurück und wendet neu an;
//! „Anwenden“ schließt sie ab (ein Undo-Schritt), Abbrechen verwirft sie.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::{MapDocument, Material, NodeId};

use crate::dialog::{bar, dialog, Kind};
use super::{elided, objects, row_background, MaterialState};
use crate::material_preview::Look;
use crate::presets::{self, Change, Parts, Patch, Source};
use crate::textures::TextureManager;
use crate::theme::Theme;

#[derive(Clone, Debug, Default, PartialEq)]
enum Pick {
    /// Vorlage des Materials beibehalten, nur die Brand Color setzen.
    #[default]
    Keep,
    Template(String),
    Own(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Category {
    All,
    Own,
    Giants(&'static str),
}

/// Alles, was das Ergebnis bestimmt.
#[derive(Clone, Debug, PartialEq)]
struct Request {
    pick: Pick,
    brand: Option<String>,
    parts: Parts,
    live: bool,
}

pub struct Preseter {
    targets: Vec<u32>,
    /// Nur für dieses Objekt (eigene Kopie), sonst überall.
    owner: Option<NodeId>,
    request: Request,
    /// Zuletzt berechneter bzw. angewendeter Stand.
    shown: Option<Request>,
    previewing: bool,
    /// Erstes Material vor und nach dem Anwenden.
    before: Option<Material>,
    after: Option<Material>,
    changes: Vec<Change>,
    error: Option<String>,
    started: bool,
    category: Category,
    search: String,
    brand_search: String,
    /// Eigenes Preset umbenennen: neuer Name.
    rename: Option<String>,
    saved: Option<String>,
    pos: Option<egui::Pos2>,
}

impl Preseter {
    pub fn new(targets: Vec<u32>, owner: Option<NodeId>) -> Preseter {
        Preseter {
            targets,
            owner,
            request: Request { pick: Pick::Keep, brand: None, parts: Parts::default(), live: true },
            shown: None,
            previewing: false,
            before: None,
            after: None,
            changes: Vec::new(),
            error: None,
            started: false,
            category: Category::All,
            search: String::new(),
            brand_search: String::new(),
            rename: None,
            saved: None,
            pos: None,
        }
    }

    /// Offene Transaktion für die Vorschau.
    pub fn previewing(&self) -> bool {
        self.previewing
    }

    fn cancel(&mut self, map: &mut MapDocument) {
        if std::mem::take(&mut self.previewing) {
            map.cancel_transaction();
        }
    }

    /// Wendet die Auswahl auf alle Ziele an; liefert das erste geänderte Material.
    fn apply(&self, st: &mut MaterialState, map: &mut MapDocument) -> Result<Option<Material>, String> {
        let mut first = None;
        for &id in &self.targets {
            let id = match self.owner {
                Some(o) => map.isolate_material(o, id).map_err(|e| e.to_string())?,
                None => id,
            };
            let Some(m) = map.material(id).cloned() else { continue };
            if let Some(p) = self.patch(st, map, &m) {
                p.apply(map, id).map_err(|e| e.to_string())?;
            }
            first = first.or_else(|| map.material(id).cloned());
        }
        Ok(first)
    }

    fn patch(&self, st: &mut MaterialState, map: &MapDocument, m: &Material) -> Option<Patch> {
        st.library(map);
        st.own();
        let lib = &st.library.as_ref()?.1;
        let brand = self.request.brand.as_deref().and_then(|b| lib.brand(b));
        let source = match &self.request.pick {
            Pick::Keep => Source::ColorOnly,
            Pick::Template(n) => Source::Template(lib.template(n)?),
            Pick::Own(n) => Source::Own(st.own.as_ref()?.list.iter().find(|p| p.name == *n)?),
        };
        Some(Patch::new(map, m, source, brand, self.request.parts))
    }

    /// Berechnet Änderungen und Vorschau neu, wenn sich die Auswahl geändert hat.
    fn update(&mut self, st: &mut MaterialState, map: &mut MapDocument) {
        if self.shown.as_ref() == Some(&self.request) {
            return;
        }
        self.cancel(map);
        self.shown = Some(self.request.clone());
        self.error = None;
        self.before = self.targets.iter().find_map(|&id| map.material(id).cloned());
        self.changes.clear();
        for &id in &self.targets {
            let Some(m) = map.material(id).cloned() else { continue };
            for c in self.patch(st, map, &m).map(|p| p.changes(map, &m)).unwrap_or_default() {
                // mehrere Materialien: jede geänderte Eigenschaft einmal zeigen
                if self.changes.iter().all(|x| x.name != c.name) {
                    self.changes.push(c);
                }
            }
        }
        if self.changes.is_empty() {
            self.after = self.before.clone();
            return;
        }
        map.begin_transaction("Preset anwenden");
        match self.apply(st, map) {
            Ok(m) => self.after = m,
            Err(e) => {
                map.cancel_transaction();
                self.error = Some(e);
                return;
            }
        }
        if self.request.live {
            self.previewing = true;
        } else {
            map.cancel_transaction();
        }
    }

    /// Zeichnet den Preseter; `false`, wenn er geschlossen wird.
    pub fn show(&mut self, ctx: &egui::Context, st: &mut MaterialState, map: &mut MapDocument, textures: Option<&TextureManager>, theme: &Theme) -> bool {
        if !std::mem::replace(&mut self.started, true) {
            // beim ersten Mal das erkannte Preset auswählen
            if let Some(m) = self.targets.first().and_then(|&id| map.material(id).cloned()) {
                let (t, b) = st.library(map).recognize(map, &m);
                self.request.pick = t.map_or(Pick::Keep, |t| Pick::Template(t.name.clone()));
                self.request.brand = b.map(|b| b.name.clone());
                self.category = t.map_or(Category::All, |t| Category::Giants(t.category));
                if let Some(b) = b {
                    self.brand_search = b.name.split('_').next().unwrap_or_default().to_lowercase();
                }
            }
        }
        self.update(st, map);
        let mut apply = false;
        let mut cancel = false;
        let title = match (&self.before, self.targets.len()) {
            (Some(m), 1) => format!("Preseter: {} (ID {})", m.name, m.material_id),
            (_, n) => format!("Preseter: {n} Materialien"),
        };
        // unten, damit der obere Teil des Viewports mit der Vorschau frei bleibt
        let size = egui::vec2(1120.0, 660.0);
        let screen = ctx.content_rect();
        let mut pos = self.pos.or_else(|| Some(egui::pos2((screen.center().x - size.x / 2.0).max(12.0), (screen.bottom() - size.y - 40.0).max(12.0))));
        let dim = !self.request.live;
        let (_, close) = dialog(ctx, "material-preseter", &title, size, &mut pos, Kind::Modal { dim }, theme, |ui| {
            egui::Panel::bottom("preseter-footer").frame(bar(theme)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let save = ui
                        .add_enabled(self.after.is_some() && self.targets.len() == 1, egui::Button::new(format!("{} Als eigenes Preset speichern", icons::BOOKMARK_SIMPLE)))
                        .on_hover_text("Speichert das Ergebnis mit Shader, Texturen und Parametern. Eigene Presets gibt es in jeder Datei.");
                    if save.clicked() {
                        self.save(st, map);
                    }
                    if let Some(s) = &self.saved {
                        ui.colored_label(theme.success.c(), s);
                    }
                    if let Some(e) = &self.error {
                        ui.colored_label(theme.error.c(), e);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let n = match self.owner {
                            Some(_) => 1,
                            None => self.targets.iter().map(|&id| st.index.users(id).len()).sum(),
                        };
                        let text = match self.owner {
                            Some(o) => format!("Nur auf {} anwenden", map.name(o)),
                            None => format!("Auf {} anwenden", objects(n)),
                        };
                        apply = ui.add_enabled(!self.changes.is_empty() && self.error.is_none(), theme.primary_button(text)).clicked();
                        cancel = ui.button("Abbrechen").clicked();
                        ui.checkbox(&mut self.request.live, "Vorschau im Viewport");
                    });
                });
            });
            let side = egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(10);
            egui::Panel::left("preseter-categories").exact_size(166.0).resizable(false).frame(side).show(ui, |ui| self.categories(ui, st, map, theme));
            let side = egui::Frame::new().fill(theme.bg_tabbar.c()).inner_margin(12);
            egui::Panel::right("preseter-result").exact_size(292.0).resizable(false).frame(side).show(ui, |ui| self.result(ui, st, map, textures, theme));
            let middle = egui::Frame::new().inner_margin(10);
            egui::Panel::right("preseter-brands").exact_size(252.0).resizable(false).frame(middle).show(ui, |ui| self.brands(ui, st, map, theme));
            egui::CentralPanel::no_frame().frame(middle).show(ui, |ui| self.tiles(ui, st, map, theme));
        });
        self.pos = pos;
        if self.shown.as_ref() != Some(&self.request) {
            ctx.request_repaint();
        }
        if apply {
            // ohne Vorschau erst jetzt anwenden
            if !self.previewing {
                map.begin_transaction("Preset anwenden");
                if let Err(e) = self.apply(st, map) {
                    map.cancel_transaction();
                    self.error = Some(e);
                    return true;
                }
            }
            self.previewing = false;
            map.commit_transaction();
            let what = match &self.request.pick {
                Pick::Keep => String::new(),
                Pick::Template(n) | Pick::Own(n) => n.clone(),
            };
            let name = [Some(what).filter(|w| !w.is_empty()), self.request.brand.clone()].into_iter().flatten().collect::<Vec<_>>().join(" + ");
            tracing::info!(success = true, "Preset {name} angewendet");
            st.merge_pending = true;
            return false;
        }
        if cancel || close {
            self.cancel(map);
            return false;
        }
        true
    }

    fn save(&mut self, st: &mut MaterialState, map: &mut MapDocument) {
        let Some(m) = self.after.clone() else { return };
        // ohne Vorschau steht das Ergebnis nicht im Dokument: kurz anwenden
        let temporary = !self.previewing && !self.changes.is_empty();
        if temporary {
            map.begin_transaction("Preset anwenden");
            if self.apply(st, map).is_err() {
                map.cancel_transaction();
                return;
            }
        }
        let base = match &self.request.pick {
            Pick::Keep => m.name.clone(),
            Pick::Template(n) | Pick::Own(n) => n.clone(),
        };
        let name = self.request.brand.as_ref().map_or(base.clone(), |b| format!("{base} {b}"));
        let current = map.material(m.material_id).cloned().unwrap_or(m);
        let preset = presets::OwnPreset::capture(map, &current, name);
        if temporary {
            map.cancel_transaction();
        }
        match st.own().add(preset) {
            Ok(n) => {
                self.saved = Some(format!("Gespeichert als „{n}“"));
                self.category = Category::Own;
                self.search.clear();
            }
            Err(e) => self.error = Some(format!("Preset nicht gespeichert: {e}")),
        }
    }

    fn categories(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, theme: &Theme) {
        let own = st.own().list.len();
        let lib = st.library(map);
        let mut rows = vec![("Alle".to_string(), Category::All, own + lib.templates.len()), ("Eigene Presets".to_string(), Category::Own, own)];
        for c in presets::CATEGORIES {
            let n = lib.templates.iter().filter(|t| t.category == c).count();
            if n > 0 {
                rows.push((c.to_string(), Category::Giants(c), n));
            }
        }
        egui::ScrollArea::vertical().id_salt("preseter-categories").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let font = egui::TextStyle::Body.resolve(ui.style());
            for (label, c, n) in rows {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 27.0), egui::Sense::click());
                row_background(ui, rect, &resp, self.category == c, theme);
                ui.painter().text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, &label, font.clone(), theme.text.c());
                ui.painter().text(rect.right_center() - egui::vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, n, font.clone(), theme.text_weak.c());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, self.category == c, &label));
                if resp.clicked() {
                    self.category = c;
                }
                if c == Category::Own {
                    ui.add_space(8.0);
                }
            }
        });
    }

    fn tiles(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, theme: &Theme) {
        ui.horizontal(|ui| {
            ui.label(icons::MAGNIFYING_GLASS);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Preset suchen, z. B. leather oder black").desired_width(f32::INFINITY));
        });
        ui.add_space(4.0);
        st.library(map);
        st.own();
        // (Auswahl, Name, Icon, Kugel)
        enum Image {
            Icon(std::path::PathBuf),
            Ball(Look),
            None,
        }
        let mut tiles: Vec<(Pick, String, Image)> = Vec::new();
        let hit = |name: &str, category: &str| presets::matches(&format!("{name} {category}"), &self.search);
        if self.category == Category::All && self.search.trim().is_empty() {
            tiles.push((Pick::Keep, "Preset beibehalten".into(), Image::None));
        }
        if matches!(self.category, Category::All | Category::Own) {
            for p in st.own.iter().flat_map(|o| &o.list).filter(|p| hit(&p.name, "eigene")) {
                let color = presets::param_color(&p.params).or_else(|| {
                    let c = p.attrs.iter().find(|(k, _)| k == "diffuseColor").map(|(_, v)| scene::math::parse_floats(v))?;
                    (c.len() >= 3).then(|| [c[0], c[1], c[2]])
                });
                tiles.push((Pick::Own(p.name.clone()), p.name.clone(), Image::Ball(Look::flat(color.unwrap_or([0.45; 3]), 0.4))));
            }
        }
        for t in st.library.iter().flat_map(|l| &l.1.templates) {
            let shown = match self.category {
                Category::All => true,
                Category::Own => false,
                Category::Giants(c) => c == t.category,
            };
            if shown && hit(&t.name, t.category) {
                let image = t.icon.clone().map_or_else(|| Image::Ball(Look::flat(presets::param_color(&t.params).unwrap_or([0.5; 3]), 0.5)), Image::Icon);
                tiles.push((Pick::Template(t.name.clone()), t.name.clone(), image));
            }
        }
        if let Some(problem) = st.library.as_ref().and_then(|l| l.1.problems.first()) {
            ui.colored_label(theme.error.c(), format!("GIANTS-Vorlagen nicht lesbar: {problem}"));
        }
        if tiles.is_empty() {
            let text = if self.category == Category::Own && self.search.is_empty() {
                "Noch keine eigenen Presets. Speichere ein fertiges Material über „Als eigenes Preset speichern“."
            } else {
                "Kein Preset gefunden"
            };
            ui.add(egui::Label::new(RichText::new(text).color(theme.text_weak.c())).wrap());
            return;
        }
        let gap = 6.0;
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        let width = ui.available_width() - ui.spacing().scroll.allocated_width();
        let per_row = ((width + gap) / (98.0 + gap)).floor().max(1.0) as usize;
        let size = egui::vec2((width - gap * (per_row - 1) as f32) / per_row as f32, 116.0);
        let small = egui::TextStyle::Small.resolve(ui.style());
        let mut picked = None;
        let scroll = egui::ScrollArea::vertical().id_salt(("preseter-tiles", format!("{:?}", self.category))).auto_shrink([false, false]);
        scroll.show_rows(ui, size.y, tiles.len().div_ceil(per_row), |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    for (pick, name, image) in tiles.iter().skip(row * per_row).take(per_row) {
                        let on = *pick == self.request.pick;
                        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                        row_background(ui, rect, &resp, on, theme);
                        if on {
                            ui.painter().rect_stroke(rect, theme.compact_radius(), egui::Stroke::new(1.0, theme.accent.c()), egui::StrokeKind::Inside);
                        }
                        let icon = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 41.0), egui::vec2(64.0, 64.0));
                        let texture = match image {
                            Image::Icon(p) => st.previews.icon(ui.ctx(), p).or_else(|| Some(st.previews.ball(ui.ctx(), &Look::flat([0.5; 3], 0.5)))),
                            Image::Ball(l) => Some(st.previews.ball(ui.ctx(), l)),
                            Image::None => None,
                        };
                        match texture {
                            Some(t) => egui::Image::new((t, icon.size())).corner_radius(theme.control_radius()).paint_at(ui, icon),
                            None => {
                                ui.painter().circle_stroke(icon.center(), 28.0, egui::Stroke::new(1.5, theme.text_weak.c()));
                                ui.painter().text(icon.center(), egui::Align2::CENTER_CENTER, icons::MINUS, egui::FontId::proportional(18.0), theme.text_weak.c());
                            }
                        }
                        // lange Namen wie plasticGraniteGrainSmallBlack an Wortgrenzen umbrechen
                        let width = |t: &str| ui.painter().layout_no_wrap(t.to_string(), small.clone(), theme.text.c()).size().x;
                        for (i, line) in wrap_name(name, size.x - 6.0, width).iter().enumerate() {
                            let g = elided(ui, line, &small, theme.text.c(), size.x - 6.0);
                            ui.painter().galley(egui::pos2(rect.center().x - g.size().x / 2.0, rect.top() + 78.0 + 15.0 * i as f32), g, theme.text.c());
                        }
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name));
                        if resp.on_hover_text(name).clicked() {
                            picked = Some(pick.clone());
                        }
                    }
                });
            }
        });
        if let Some(p) = picked {
            // eigene Presets bringen ihre Texturen mit, Vorlagen füllen nur Lücken
            self.request.parts.replace_base = matches!(p, Pick::Own(_));
            self.request.pick = p;
            self.rename = None;
            self.saved = None;
        }
    }

    /// Sind Brand Colors für das Ergebnis möglich?
    fn takes_brand(&self, st: &MaterialState) -> bool {
        match &self.request.pick {
            Pick::Template(_) | Pick::Keep => true,
            Pick::Own(n) => st.own.as_ref().and_then(|o| o.list.iter().find(|p| p.name == *n)).is_some_and(|p| p.is_vehicle()),
        }
    }

    fn brands(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, theme: &Theme) {
        let enabled = self.takes_brand(st);
        let lib = st.library(map);
        let hits = lib.find_brands(&self.brand_search);
        ui.horizontal(|ui| {
            ui.strong("Brand Color");
            ui.label(RichText::new(format!("{} von {}", hits.len(), lib.brands.len())).color(theme.text_weak.c()));
        });
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                ui.label(icons::MAGNIFYING_GLASS);
                ui.add(egui::TextEdit::singleline(&mut self.brand_search).hint_text("Marke oder Farbe, z. B. fendt grün").desired_width(f32::INFINITY));
            });
            if !enabled {
                ui.add(egui::Label::new(RichText::new("Dieses Preset hat keinen vehicleShader und damit keine Brand Color.").small().color(theme.text_weak.c())).wrap());
            }
            ui.spacing_mut().item_spacing.y = 1.0;
            let font = egui::TextStyle::Body.resolve(ui.style());
            let small = egui::TextStyle::Small.resolve(ui.style());
            let row_h = 37.0;
            let mut picked = None;
            egui::ScrollArea::vertical().id_salt("preseter-brands").auto_shrink([false, false]).show_rows(ui, row_h, hits.len() + 1, |ui, range| {
                for i in range {
                    let brand = i.checked_sub(1).map(|i| hits[i]);
                    let on = self.request.brand.as_deref() == brand.map(|b| b.name.as_str());
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
                    row_background(ui, rect, &resp, on, theme);
                    let field = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 6.0), egui::vec2(25.0, 25.0));
                    let fill = brand.map_or(egui::Color32::TRANSPARENT, |b| {
                        let c = b.color().map(|v| v.clamp(0.0, 1.0));
                        egui::Rgba::from_rgb(c[0], c[1], c[2]).into()
                    });
                    ui.painter().rect(field, theme.compact_radius(), fill, egui::Stroke::new(1.0, theme.border.c()), egui::StrokeKind::Inside);
                    let (name, info) = brand.map_or(("Keine Brand Color", "Farbe des Presets oder des Materials"), |b| (b.name.as_str(), b.info.as_str()));
                    let w = rect.width() - 44.0;
                    let g = elided(ui, name, &font, theme.text.c(), w);
                    ui.painter().galley(rect.min + egui::vec2(39.0, 3.0), g, theme.text.c());
                    let g = elided(ui, info, &small, theme.text_weak.c(), w);
                    ui.painter().galley(rect.min + egui::vec2(39.0, 19.0), g, theme.text_weak.c());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name));
                    let tip = brand.map_or(String::new(), |b| b.params.iter().map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join("\n"));
                    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(format!("{name}\n{tip}")) };
                    if resp.clicked() {
                        picked = Some(brand.map(|b| b.name.clone()));
                    }
                }
            });
            if let Some(b) = picked {
                // ohne vehicleShader gilt gleich die Vorlage, die GIANTS für die Farbe benutzt
                let vehicle = self.before.as_ref().is_some_and(|m| presets::has_vehicle_shader(map, m));
                if self.request.pick == Pick::Keep && !vehicle {
                    if let Some(t) = b.as_deref().and_then(|b| lib.brand(b)).and_then(|b| lib.parent_of(b)) {
                        self.request.pick = Pick::Template(t.name.clone());
                    }
                }
                self.request.brand = b;
                self.saved = None;
            }
        });
    }

    fn result(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, textures: Option<&TextureManager>, theme: &Theme) {
        let weak = theme.text_weak.c();
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            if let Some(m) = &self.before {
                st.previews.show(ui, map, m, textures, 74.0).on_hover_text("Jetzt");
            }
            ui.label(RichText::new(icons::ARROW_RIGHT).size(18.0).color(weak));
            if let Some(m) = &self.after {
                st.previews.show(ui, map, m, textures, 110.0).on_hover_text("Danach");
            }
        });
        egui::ScrollArea::vertical().id_salt("preseter-result").auto_shrink([false, false]).show(ui, |ui| {
            if let Pick::Own(name) = self.request.pick.clone() {
                self.own_actions(ui, st, &name);
            }
            // GIANTS nennt zu manchen Farben eine eigene Vorlage
            let parent = self.request.brand.as_deref().and_then(|b| st.library(map).brand(b)).and_then(|b| b.parent.clone());
            if let Some(parent) = parent.filter(|p| self.request.pick != Pick::Template(p.clone()) && !matches!(self.request.pick, Pick::Own(_))) {
                egui::Frame::new().fill(theme.bg_card.c()).corner_radius(theme.control_radius()).inner_margin(8).show(ui, |ui| {
                    ui.add(egui::Label::new(format!("GIANTS benutzt für diese Farbe das Preset {parent}.")).wrap());
                    if ui.button("Dieses Preset nehmen").clicked() {
                        self.request.pick = Pick::Template(parent);
                    }
                });
                ui.add_space(4.0);
            }
            ui.strong("Übernehmen");
            let own = matches!(self.request.pick, Pick::Own(_));
            let p = &mut self.request.parts;
            if !own {
                if matches!(self.request.pick, Pick::Template(_)) {
                    ui.checkbox(&mut p.detail, "Detail-Texturen");
                }
                ui.checkbox(&mut p.color, "Farbe");
                ui.checkbox(&mut p.surface, "Glätte, Metall, Klarlack, Porosität");
            }
            if self.request.pick != Pick::Keep {
                ui.checkbox(&mut p.replace_base, "Vorhandene Texturen ersetzen")
                    .on_hover_text("Diffuse, Normal und Gloss Map. Aus: vorhandene bleiben, nur fehlende werden ergänzt.");
            }
            ui.add_space(6.0);
            ui.strong("Das ändert sich");
            if self.changes.is_empty() {
                ui.add(egui::Label::new(RichText::new("Nichts, das Material hat diese Werte schon.").color(weak)).wrap());
            }
            for c in &self.changes {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(&c.name).small().color(weak));
                let color = c.name == "colorScale";
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 40.0) / 2.0 - if color { 22.0 } else { 0.0 };
                    let side = |ui: &mut egui::Ui, v: &Option<String>, c: egui::Color32, detail: bool| {
                        if let Some(v) = v.as_ref().filter(|_| color) {
                            let f = scene::math::parse_floats(v);
                            if f.len() >= 3 {
                                super::swatch(ui, [f[0], f[1], f[2]], 14.0, theme);
                            }
                        }
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let mut text = short(v.as_deref());
                        if let Some((base, _)) = text.rsplit_once('_').filter(|_| detail) {
                            // der Name der Zeile sagt schon, ob diffuse, normal oder specular
                            text.truncate(base.len());
                        }
                        let g = elided(ui, &text, &font, c, w);
                        let r = ui.label(g);
                        if let Some(v) = v {
                            r.on_hover_text(v);
                        }
                    };
                    let detail = c.name.starts_with("detail");
                    side(ui, &c.old, weak, detail);
                    ui.label(RichText::new(icons::ARROW_RIGHT).small().color(weak));
                    side(ui, &c.new, theme.text_strong.c(), detail);
                });
                ui.add_space(3.0);
            }
            if !own && !self.request.parts.replace_base && self.request.pick != Pick::Keep {
                ui.add(egui::Label::new(RichText::new("Vorhandene Diffuse, Normal und Gloss Map bleiben erhalten.").small().color(weak)).wrap());
            }
        });
    }

    /// Eigenes Preset umbenennen oder löschen.
    fn own_actions(&mut self, ui: &mut egui::Ui, st: &mut MaterialState, name: &str) {
        ui.horizontal(|ui| match &mut self.rename {
            Some(text) => {
                let edit = ui.add(egui::TextEdit::singleline(text).desired_width(170.0));
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button(icons::CHECK).on_hover_text("Umbenennen").clicked() || enter {
                    let new = text.trim().to_string();
                    match st.own().rename(name, &new) {
                        Ok(()) => {
                            self.request.pick = Pick::Own(new);
                            self.rename = None;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                if ui.button(icons::X).on_hover_text("Abbrechen").clicked() {
                    self.rename = None;
                }
            }
            None => {
                if ui.button(format!("{} Umbenennen", icons::PENCIL_SIMPLE)).clicked() {
                    self.rename = Some(name.to_string());
                }
                if ui.button(format!("{} Löschen", icons::TRASH)).on_hover_text("Löscht nur das Preset, keine Materialien").clicked() {
                    match st.own().remove(name) {
                        Ok(()) => self.request.pick = Pick::Keep,
                        Err(e) => self.error = Some(e),
                    }
                }
            }
        });
        ui.add_space(4.0);
    }
}

/// Dateien ohne Ordner, Zahlen gekürzt.
fn short(v: Option<&str>) -> String {
    let Some(v) = v else { return "Standard".into() };
    let f = scene::math::parse_floats(v);
    if !f.is_empty() && f.len() == v.split_whitespace().count() {
        return f.iter().map(|x| format!("{}", (x * 1000.0).round() / 1000.0)).collect::<Vec<_>>().join(" ");
    }
    v.rsplit(['/', '\\']).next().unwrap_or(v).to_string()
}

/// Höchstens zwei Zeilen, umbrochen an Wortgrenzen (`plasticGranite|GrainSmall`, Leerzeichen, `_`).
fn wrap_name(name: &str, max: f32, width: impl Fn(&str) -> f32) -> Vec<String> {
    if width(name) <= max {
        return vec![name.to_string()];
    }
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let best = chars
        .windows(2)
        .filter(|w| (w[0].1.is_lowercase() && w[1].1.is_uppercase()) || matches!(w[0].1, ' ' | '_'))
        .map(|w| w[1].0)
        .take_while(|&i| width(name[..i].trim_end()) <= max)
        .last();
    match best {
        Some(i) => vec![name[..i].trim_end().to_string(), name[i..].to_string()],
        None => vec![name.to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::doc;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files/>
  <Materials>
    <Material name="paint" materialId="1" diffuseColor="1 0 0 1"/>
  </Materials>
  <Scene>
    <Shape name="a" materialIds="1" nodeId="1"/>
    <Shape name="b" materialIds="1" nodeId="2"/>
  </Scene>
</i3D>"#;

    fn state() -> MaterialState {
        let preset = presets::OwnPreset { name: "blau".into(), attrs: vec![("diffuseColor".into(), "0 0 1 1".into())], ..Default::default() };
        let mut st = MaterialState::default();
        let mut own = presets::OwnPresets::default();
        own.list.push(preset);
        st.own = Some(own);
        // leere Bibliothek statt Basegame
        st.library = Some((scene::PathConfig::default().data_dir, Default::default()));
        st
    }

    #[test]
    fn preview_is_taken_back_when_cancelled() {
        let mut map = doc(XML);
        let original = map.document().write();
        let mut st = state();
        let mut p = Preseter::new(vec![1], None);
        p.request.pick = Pick::Own("blau".into());
        p.update(&mut st, &mut map);
        assert!(p.previewing() && map.in_transaction());
        assert_eq!(map.material(1).unwrap().diffuse_color, Some([0.0, 0.0, 1.0, 1.0]));
        // andere Auswahl: Vorschau weg, nichts zu ändern
        p.request.pick = Pick::Keep;
        p.update(&mut st, &mut map);
        assert!(!p.previewing() && !map.in_transaction());
        assert_eq!(map.document().write(), original);
        p.request.pick = Pick::Own("blau".into());
        p.update(&mut st, &mut map);
        p.cancel(&mut map);
        assert_eq!(map.document().write(), original);
        assert!(!map.can_undo());
    }

    #[test]
    fn owner_gets_a_copy_and_without_live_nothing_stays_applied() {
        let mut map = doc(XML);
        let original = map.document().write();
        let mut st = state();
        let a = map.find_by_name("a").unwrap();
        let mut p = Preseter::new(vec![1], Some(a));
        p.request.pick = Pick::Own("blau".into());
        p.request.live = false;
        p.update(&mut st, &mut map);
        assert_eq!(map.document().write(), original, "ohne Vorschau unverändert");
        assert_eq!(p.after.as_ref().unwrap().diffuse_color, Some([0.0, 0.0, 1.0, 1.0]));
        p.request.live = true;
        p.update(&mut st, &mut map);
        map.commit_transaction();
        assert_eq!(map.attr(a, "materialIds").as_deref(), Some("2"));
        assert_eq!(map.attr(map.find_by_name("b").unwrap(), "materialIds").as_deref(), Some("1"));
        assert_eq!(map.undo_label(), Some("Preset anwenden"));
        assert!(map.undo() && !map.can_undo());
        assert_eq!(map.document().write(), original);
    }

    #[test]
    fn values_are_shortened_for_the_comparison() {
        assert_eq!(short(Some("$data/shared/detailLibrary/x/leather1_diffuse.png")), "leather1_diffuse.png");
        assert_eq!(short(Some("0.0912 0.0914 0.0918")), "0.091 0.091 0.092");
        assert_eq!(short(None), "Standard");
        let wrap = |n: &str, max: usize| wrap_name(n, max as f32, |t| t.chars().count() as f32);
        assert_eq!(wrap("plasticGraniteGrainSmall", 16), ["plasticGranite", "GrainSmall"]);
        assert_eq!(wrap("rubber FENDT_GREY2", 12), ["rubber", "FENDT_GREY2"]);
        assert_eq!(wrap("chrome", 12), ["chrome"]);
    }
}
