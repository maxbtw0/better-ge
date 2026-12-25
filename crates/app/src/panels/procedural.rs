//! Fenster „Prozedurale Platzierung“ (Kategorie Map): links Presets bzw. Masken und Regeln, in der Mitte die
//! Zusammenstellung mit Prozentanteilen, rechts der Katalog mit Bildern (Bäume, Foliage je Wachstumsphase, Texturen).
//! Malen und Regeln: [`crate::procedural`].

use std::path::PathBuf;

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::procedural::{basegame_trees, tree_label, Kind, Preset, Rule, RuleScript, Source, TreeEntry, LOCK_FOLIAGE, LOCK_TEXTURE, LOCK_TREES};

use super::widgets::{self, form_row, group, Thumb, Thumbs, FOOTER_BUTTON};
use super::OpenMap;
use crate::dialog::bar;
use crate::procedural::{MaskTarget, Mode, ProceduralConfig};
use crate::terrain_brush::{foliage_target, BrushState, BrushTab, PenShape};
use crate::theme::Theme;

const LABEL: f32 = 110.0;
/// Schmaler werden die drei Spalten unbrauchbar.
const MIN_WIDTH: f32 = 840.0;
/// Kachel im Katalog und in der Zusammenstellung.
const TILE: egui::Vec2 = vec2(96.0, 116.0);
const ITEM_WIDTH: f32 = 116.0;
const IMAGE: f32 = 76.0;
const ICON: usize = 96;

/// Foliage-Ebene mit den Wachstumsphasen aus ihrer XML.
struct FoliageEntry {
    name: String,
    xml: Option<PathBuf>,
    /// (Zustand ab 1, Name, hat Pflanzen)
    states: Vec<(u32, String, bool)>,
}

#[derive(Default)]
pub struct ProceduralPanel {
    kind: Option<Kind>,
    search: String,
    thumbs: Thumbs,
    trees: widgets::Background<Vec<TreeEntry>>,
    foliage: widgets::Background<Vec<FoliageEntry>>,
    /// Wofür `foliage` gilt: Name und XML je Ebene.
    foliage_key: Vec<(String, Option<PathBuf>)>,
    /// Neue Maske: Name im Eingabefeld.
    new_mask: Option<String>,
    /// Regel in Bearbeitung, wird nach dem Loslassen geschrieben.
    draft: Option<(usize, Rule)>,
}

impl ProceduralPanel {
    pub fn reset(&mut self) {
        let (thumbs, trees) = (std::mem::take(&mut self.thumbs), std::mem::take(&mut self.trees));
        *self = Self { thumbs, trees, kind: self.kind, ..Default::default() };
    }

    fn load(&mut self, ctx: &egui::Context, o: &OpenMap) {
        let paths = o.map.path_config().clone();
        self.trees.start("tree-list", move || basegame_trees(&paths));
        self.trees.poll(ctx);
        let types: Vec<(String, Option<PathBuf>, u32)> = o
            .map
            .foliage_system()
            .map(|fs| fs.multi_layers.into_iter().flat_map(|m| m.types).map(|t| (t.name, t.xml)).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(name, xml)| foliage_target(&o.map, &name).map(|t| (name, xml, t.max_state())))
            .collect();
        let key: Vec<_> = types.iter().map(|t| (t.0.clone(), t.1.clone())).collect();
        if self.foliage_key != key {
            self.foliage_key = key;
            self.foliage = Default::default();
        }
        self.foliage.start("foliage-phases", move || types.into_iter().map(|(name, xml, max)| read_phases(name, xml, max)).collect());
        self.foliage.poll(ctx);
    }
}

/// Wachstumsphasen einer Ebene; Namen wie in der Foliage-XML.
fn read_phases(name: String, xml: Option<PathBuf>, max: u32) -> FoliageEntry {
    let layer = xml.as_deref().and_then(|p| render::assets::foliage_xml::FoliageXml::load(p).ok()).and_then(|x| x.layers.into_iter().next());
    let states = match layer {
        Some(l) => l.states.into_iter().enumerate().map(|(i, s)| (i as u32 + 1, s.name, !s.shapes.is_empty())).filter(|s| s.0 <= max).collect(),
        None => (1..=max.min(16)).map(|s| (s, format!("Zustand {s}"), true)).collect(),
    };
    FoliageEntry { name, xml, states }
}

// ------------------------------------------------------------------ Bilder und Namen

/// Anzeigename: (Titel, Zusatz).
fn names(source: &Source, foliage: &[FoliageEntry]) -> (String, String) {
    match source {
        Source::Tree { file } => (tree_label(file), file.clone()),
        Source::Texture { name } => (name.clone(), "Bodentextur".into()),
        Source::Other { object } => (object.clone(), "Objekt, das nur der GIANTS Editor platziert".into()),
        Source::Foliage { name, state } => {
            let phase = foliage.iter().find(|f| &f.name == name).and_then(|f| f.states.iter().find(|s| s.0 == *state)).map_or_else(|| format!("Zustand {state}"), |s| s.1.clone());
            (format!("{name}\n{phase}"), format!("Foliage „{name}“, Wachstumsphase {state}: {phase}"))
        }
    }
}

fn thumb(ctx: &egui::Context, thumbs: &mut Thumbs, source: &Source, foliage: &[FoliageEntry], o: &OpenMap) -> Thumb {
    let paths = o.map.path_config().clone();
    match source {
        Source::Tree { file } => {
            let path = o.map.resolve_path(file);
            thumbs.get(ctx, &path, move |p| crate::asset_preview::render(p, &paths))
        }
        Source::Foliage { name, state } => {
            let Some(xml) = foliage.iter().find(|f| &f.name == name).and_then(|f| f.xml.clone()) else { return Thumb::Missing };
            let state = *state;
            thumbs.get(ctx, &xml.join(format!("#{state}")), move |_| {
                let i = crate::foliage_icons::state_icon(&xml, Some(state), &paths, ICON).ok()?;
                Some((i.size as u32, i.size as u32, i.rgba))
            })
        }
        Source::Texture { name } => {
            let detail = o.terrain_tex.layers.as_ref().and_then(|l| {
                let first = l.combined.iter().find(|c| &c.name == name).and_then(|c| c.layers.first()).unwrap_or(name);
                l.layers.get(l.index_of(first)?)?.detail.clone()
            });
            let Some(detail) = detail else { return Thumb::Missing };
            thumbs.get(ctx, &detail, super::ground_textures::load_thumb)
        }
        Source::Other { .. } => Thumb::Missing,
    }
}

fn paint_thumb(ui: &egui::Ui, rect: egui::Rect, thumb: Thumb, kind: Kind, theme: &Theme) {
    match thumb {
        Thumb::Ready(id) => {
            egui::Image::new((id, rect.size())).corner_radius(theme.compact_radius()).paint_at(ui, rect);
        }
        _ => {
            let icon = match (thumb, kind) {
                (Thumb::Pending, _) => icons::HOURGLASS,
                (_, Kind::Tree) => icons::TREE,
                (_, Kind::Foliage) => icons::PLANT,
                (_, Kind::Texture) => icons::SQUARES_FOUR,
            };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(28.0), theme.text_weak.c());
        }
    }
}

/// Höchstens zweizeiliger, mittiger Text unter einem Bild.
fn caption(ui: &egui::Ui, rect: egui::Rect, text: &str, theme: &Theme) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, theme.text.c(), rect.width());
    job.halign = egui::Align::Center;
    job.wrap = egui::text::TextWrapping { max_width: rect.width(), max_rows: 2, break_anywhere: false, ..Default::default() };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(egui::pos2(rect.center().x, rect.top()), galley, theme.text.c());
}

// ------------------------------------------------------------------ Fenster

pub fn ui(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, open: Option<&mut OpenMap>, theme: &Theme) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    if o.map.terrain_node().is_none() {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Die Map hat kein Terrain.").weak()));
        return;
    }
    let before = (brush.cfg.clone(), brush.active);
    st.load(ui.ctx(), o);
    let mut layout = |ui: &mut egui::Ui| {
        let margin = egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 6 });
        egui::Panel::bottom(egui::Id::new("procedural-footer")).frame(bar(theme)).show(ui, |ui| footer(ui, brush, o, theme));
        egui::Panel::left(egui::Id::new("procedural-list")).resizable(true).default_size(230.0).size_range(190.0..=340.0).frame(margin).show(ui, |ui| list(ui, st, brush, o, theme));
        egui::Panel::right(egui::Id::new("procedural-catalog")).resizable(true).default_size(330.0).size_range(220.0..=640.0).frame(margin).show(ui, |ui| catalog(ui, st, brush, o, theme));
        margin.show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt("procedural-content").auto_shrink([false, false]).show(ui, |ui| content(ui, st, brush, o, theme));
        });
    };
    // Schmal angedockt: lieber quer scrollen als die drei Spalten quetschen.
    if ui.available_width() < MIN_WIDTH {
        let height = ui.available_height() - ui.spacing().scroll.allocated_width() - 4.0;
        egui::ScrollArea::horizontal().id_salt("procedural-narrow").auto_shrink([false, false]).show(ui, |ui| {
            ui.allocate_ui(vec2(MIN_WIDTH, height), |ui| {
                ui.set_min_size(vec2(MIN_WIDTH, height));
                layout(ui);
            });
        });
    } else {
        layout(ui);
    }
    commit_draft(ui.ctx(), st, brush, o);
    if (&brush.cfg, brush.active) != (&before.0, before.1) {
        brush.changed = true;
        // Der Viewport zeigt Pinselkreis und Maske, auch wenn dieses Fenster ausgelöst ist
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
}

fn footer(ui: &mut egui::Ui, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let height = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let painting = brush.active && brush.cfg.tab == BrushTab::Placement;
        let masks = brush.cfg.procedural.mode == Mode::Masks;
        if masks {
            let run = theme.primary_button("Regeln ausführen").min_size(vec2(FOOTER_BUTTON, 0.0));
            let hint = "Alle eingeschalteten Regeln auf der ganzen Map ausführen. Vorher wird in ihren Masken aufgeräumt: Foliage dieser Regeln und alles in der Zielgruppe wird neu verteilt.";
            if ui.add(run).on_hover_text(hint).clicked() {
                let result = brush.procedural.run_all(&brush.cfg.procedural, o);
                brush.message.report("Regeln ausgeführt", result, |s| {
                    let skipped = if s.skipped.is_empty() { String::new() } else { format!(" – übersprungen: {}", s.skipped.join("; ")) };
                    s.text() + &skipped
                });
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            }
        }
        let (icon, text) = if painting { (icons::PAUSE, "Malen beenden") } else { (icons::PAINT_BRUSH_BROAD, "Malen") };
        let label = format!("{icon} {text}");
        let button = if painting || masks { egui::Button::selectable(painting, label) } else { theme.primary_button(label) };
        let hint = "Malmodus im Viewport ein- und ausschalten. Links malt, rechts entfernt, Alt gehört der Kamera, Strg+Mausrad ändert die Größe.";
        if ui.add(button.min_size(vec2(FOOTER_BUTTON, 0.0))).on_hover_text(hint).clicked() {
            brush.active = !painting;
            brush.cfg.tab = BrushTab::Placement;
            brush.window_open = true;
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if masks {
                ui.checkbox(&mut brush.cfg.procedural.live, "Beim Malen platzieren").on_hover_text("Die Regeln der Maske füllen neu gemalte Stellen sofort (im GE „On the Fly“)");
                ui.add_space(8.0);
            }
            let hint = if painting { "Links malen · rechts entfernen · Alt = Kamera" } else { "" };
            brush.message.show_in_footer(ui, theme, hint);
        });
    });
}

fn row(ui: &mut egui::Ui, text: &str, note: &str, selected: bool, theme: &Theme) -> egui::Response {
    let (rect, resp) = widgets::list_row(ui, 26.0, selected, egui::Color32::TRANSPARENT, theme);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, text));
    let small = egui::TextStyle::Small.resolve(ui.style());
    let right = ui.painter().text(rect.right_center() - vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, note, small, theme.text_weak.c());
    let font = egui::TextStyle::Body.resolve(ui.style());
    let clip = egui::Rect::from_min_max(rect.min, egui::pos2(right.left() - 4.0, rect.max.y));
    ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(rect.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, text, font, theme.text.c());
    resp
}

fn icon_button(ui: &mut egui::Ui, enabled: bool, icon: &str, hint: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(icon).min_size(vec2(28.0, 0.0))).on_hover_text(hint).clicked()
}

// ------------------------------------------------------------------ Links

fn list(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    ui.horizontal(|ui| {
        for mode in Mode::ALL {
            let button = egui::Button::selectable(brush.cfg.procedural.mode == mode, mode.label()).min_size(vec2(width, ui.spacing().interact_size.y + 2.0));
            if ui.add(button).on_hover_text(mode.hint()).clicked() {
                brush.cfg.procedural.mode = mode;
                brush.message = Default::default();
            }
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().id_salt("procedural-list").auto_shrink([false, false]).show(ui, |ui| match brush.cfg.procedural.mode {
        Mode::Free => preset_list(ui, &mut brush.cfg.procedural, theme),
        Mode::Masks => {
            mask_list(ui, st, brush, o, theme);
            ui.add_space(8.0);
            rule_list(ui, st, brush, o, theme);
        }
    });
}

fn preset_list(ui: &mut egui::Ui, cfg: &mut ProceduralConfig, theme: &Theme) {
    ui.label(RichText::new("Presets").strong());
    ui.horizontal(|ui| {
        if icon_button(ui, true, icons::PLUS, "Neues, leeres Preset") {
            cfg.add_preset(Preset { name: "Neues Preset".into(), ..Default::default() });
        }
        let current = cfg.preset().cloned();
        if icon_button(ui, current.is_some(), icons::COPY, "Preset duplizieren") {
            cfg.add_preset(current.clone().expect("aktiv"));
        }
        if icon_button(ui, current.is_some(), icons::TRASH, "Preset löschen") {
            cfg.presets.remove(cfg.selected);
            cfg.selected = cfg.selected.min(cfg.presets.len().saturating_sub(1));
        }
    });
    let mut chosen = None;
    for (i, p) in cfg.presets.iter().enumerate() {
        if row(ui, &p.name, &p.items.len().to_string(), i == cfg.selected, theme).clicked() {
            chosen = Some(i);
        }
    }
    cfg.selected = chosen.unwrap_or(cfg.selected);
    if cfg.presets.is_empty() {
        ui.label(RichText::new("Noch kein Preset. Mit + legst du eines an.").weak());
    }
}

fn mask_list(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let target = brush.procedural.mask_target(&o.map);
    ui.label(RichText::new("Masken").strong());
    ui.horizontal(|ui| {
        if icon_button(ui, true, icons::PLUS, "Neue Maske: eine Graustufen-PNG neben der Map") {
            st.new_mask = Some(String::new());
        }
        let name = match &target {
            Some(MaskTarget::Mask(n)) => Some(n.clone()),
            _ => None,
        };
        if icon_button(ui, name.is_some(), icons::TRASH, "Maske samt ihren Regeln aus der Map nehmen. Die PNG bleibt liegen.") {
            st.draft = None;
            let name = name.expect("aktiv");
            let r = o.map.remove_placement_mask(&name);
            brush.message.report("Maske gelöscht", r, |_| name);
        }
        ui.checkbox(&mut brush.cfg.procedural.show_mask, "Anzeigen").on_hover_text("Gewählte Maske im Viewport einfärben");
    });
    if let Some(name) = &mut st.new_mask {
        let (mut create, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(name).hint_text("Name, z. B. Wald").desired_width((ui.available_width() - 66.0).max(60.0)));
            create = (ui.button(icons::CHECK).on_hover_text("Anlegen").clicked() || r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) && !name.trim().is_empty();
            cancel = ui.button(icons::X).on_hover_text("Abbrechen").clicked();
        });
        if create {
            let name = name.trim().to_string();
            let r = o.map.add_placement_mask(&name);
            if r.is_ok() {
                brush.procedural.target = Some(MaskTarget::Mask(name.clone()));
                st.new_mask = None;
            }
            brush.message.report("Maske angelegt", r, |_| name);
        } else if cancel {
            st.new_mask = None;
        }
    }
    let rules: Vec<String> = brush.procedural.rules(&o.map).iter().map(|r| r.mask.clone()).collect();
    for m in o.map.placement_masks() {
        let here = MaskTarget::Mask(m.name.clone());
        let n = rules.iter().filter(|r| **r == m.name).count();
        let note = if n == 0 { String::new() } else { format!("{n} Regel(n)") };
        if row(ui, &m.name, &note, target.as_ref() == Some(&here), theme).on_hover_text(&m.filename).clicked() {
            brush.procedural.target = Some(here);
            // Zur ersten Regel der Maske springen
            if let Some(i) = rules.iter().position(|r| *r == m.name) {
                brush.procedural.rule = i;
            }
        }
    }
    let block = target == Some(MaskTarget::Block);
    let hint = "Blockmaske wie im GE: Wo sie gemalt ist, platziert keine Regel und kein Pinsel, was du unter „Sperren“ ankreuzt.";
    if row(ui, "Sperren (Blockmaske)", icons::LOCK_SIMPLE, block, theme).on_hover_text(hint).clicked() {
        brush.procedural.target = Some(MaskTarget::Block);
        if brush.procedural.block_bits == 0 {
            brush.procedural.block_bits = LOCK_TEXTURE | LOCK_FOLIAGE | LOCK_TREES;
        }
    }
    if block {
        ui.horizontal_wrapped(|ui| lock_boxes(ui, &mut brush.procedural.block_bits));
    }
}

fn lock_boxes(ui: &mut egui::Ui, bits: &mut u32) {
    for (bit, label) in [(LOCK_TREES, "Bäume"), (LOCK_FOLIAGE, "Foliage"), (LOCK_TEXTURE, "Texturen")] {
        let mut on = *bits & bit != 0;
        if ui.checkbox(&mut on, label).changed() {
            *bits ^= bit;
        }
    }
}

fn rule_list(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let rules = brush.procedural.rules(&o.map).to_vec();
    let sel = brush.procedural.rule.min(rules.len().saturating_sub(1));
    let has = !rules.is_empty();
    let mask = match brush.procedural.mask_target(&o.map) {
        Some(MaskTarget::Mask(n)) => Some(n),
        _ => None,
    };
    ui.label(RichText::new("Regeln").strong()).on_hover_text("Eine Regel füllt eine Maske mit einer Zusammenstellung. Die Liste wird von oben nach unten ausgeführt.");
    let mut result: Result<Option<usize>, scene::SceneError> = Ok(None);
    let mut script_for = None;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(mask.is_some(), |ui| {
            let menu = egui::containers::menu::MenuButton::new(icons::PLUS);
            let r = menu.ui(ui, |ui| {
                let mut add = |ui: &mut egui::Ui, p: Preset| {
                    result = o.map.set_placement_rule(None, &Rule::new(mask.as_deref().unwrap_or_default(), p)).map(Some);
                    ui.close();
                };
                if ui.button("Leere Regel").clicked() {
                    add(ui, Preset { name: mask.clone().unwrap_or_default(), ..Default::default() });
                }
                if ui.button("Eigenes Python-Skript").on_hover_text("Legt ein Skript aus einer Vorlage an, das die Maske nach deiner eigenen Logik füllt").clicked() {
                    script_for = mask.clone();
                    ui.close();
                }
                if !brush.cfg.procedural.presets.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("Aus Preset").weak());
                }
                for p in &brush.cfg.procedural.presets {
                    if ui.button(&p.name).clicked() {
                        add(ui, p.clone());
                    }
                }
            });
            r.0.on_hover_text("Neue Regel für die gewählte Maske").on_disabled_hover_text("Zuerst eine Maske anlegen");
        });
        if icon_button(ui, has && sel > 0, icons::ARROW_UP, "Früher ausführen") {
            result = o.map.move_placement_rule(sel, true).map(Some);
        }
        if icon_button(ui, has && sel + 1 < rules.len(), icons::ARROW_DOWN, "Später ausführen") {
            result = o.map.move_placement_rule(sel, false).map(Some);
        }
        if icon_button(ui, has, icons::FLOPPY_DISK, "Zusammenstellung der Regel als Preset speichern, auch für andere Maps") {
            brush.cfg.procedural.add_preset(rules[sel].preset.clone());
            brush.message.ok("Als Preset gespeichert");
        }
        if icon_button(ui, has, icons::TRASH, "Regel löschen") {
            result = o.map.remove_placement_rule(sel).map(|_| Some(sel.saturating_sub(1)));
        }
    });
    if let Some(mask) = script_for {
        match crate::procedural::new_script(&o.map, &mask) {
            Ok(file) => {
                let preset = Preset { name: format!("{mask} Python"), ..Default::default() };
                result = o.map.set_placement_rule(None, &Rule { python: Some(file.clone()), ..Rule::new(&mask, preset) }).map(Some);
                open_script(brush, o, &file);
            }
            Err(e) => brush.message.fail(e),
        }
    }
    for (i, r) in rules.iter().enumerate() {
        ui.horizontal(|ui| {
            let mut on = r.enabled;
            if ui.add(egui::Checkbox::without_text(&mut on)).on_hover_text("Regel ausführen").changed() {
                result = o.map.enable_placement_rule(i, on).map(|_| Some(i));
            }
            let python = format!("{} {}", icons::FILE_PY, r.mask);
            let note = if !r.editable() { "GE" } else if r.python.is_some() { &python } else { &r.mask };
            if row(ui, &r.preset.name, note, i == sel, theme).clicked() {
                result = Ok(Some(i));
                if r.editable() && !r.mask.is_empty() {
                    brush.procedural.target = Some(MaskTarget::Mask(r.mask.clone()));
                }
            }
        });
    }
    if !has {
        ui.label(RichText::new("Noch keine Regel. Lege eine Maske an und füge mit + ein Preset hinzu.").weak());
    }
    match result {
        Ok(Some(i)) => {
            st.draft = None;
            brush.procedural.rule = i;
        }
        Ok(None) => {}
        Err(e) => brush.message.fail(e.to_string()),
    }
}

// ------------------------------------------------------------------ Mitte

/// Führt `edit` auf dem gewählten Preset bzw. der gewählten Regel aus. `false`: es gibt nichts zu bearbeiten.
fn edit_preset(st: &mut ProceduralPanel, brush: &mut BrushState, o: &OpenMap, edit: impl FnOnce(&mut Preset)) -> bool {
    if brush.cfg.procedural.mode == Mode::Free {
        let i = brush.cfg.procedural.selected;
        return brush.cfg.procedural.presets.get_mut(i).map(edit).is_some();
    }
    let rules = brush.procedural.rules(&o.map);
    let Some(i) = rules.len().checked_sub(1).map(|last| last.min(brush.procedural.rule)) else { return false };
    let stored = &brush.procedural.rules(&o.map)[i];
    if !stored.editable() {
        return false;
    }
    let mut rule = match &st.draft {
        Some((at, r)) if *at == i => r.clone(),
        _ => stored.clone(),
    };
    edit(&mut rule.preset);
    st.draft = (rule.preset != stored.preset || rule.mask != stored.mask).then_some((i, rule));
    true
}

/// Geänderte Regel schreiben, sobald die Maus losgelassen ist: ein Ziehen am Prozentwert ist ein Undo-Schritt.
fn commit_draft(ctx: &egui::Context, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap) {
    if st.draft.is_none() || ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused() || o.map.in_transaction() {
        return;
    }
    let (i, rule) = st.draft.take().expect("geprüft");
    if let Err(e) = o.map.set_placement_rule(Some(i), &rule) {
        brush.message.fail(e.to_string());
    }
}

fn content(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let foliage = st.foliage.get();
    let foliage = foliage.as_deref().map_or(&[][..], |v| v);
    let mut thumbs = std::mem::take(&mut st.thumbs);
    let mut kind = st.kind;
    let masks = brush.cfg.procedural.mode == Mode::Masks;
    let shown = edit_preset(st, brush, o, |p| {
        group(ui, theme, "Zusammenstellung", |ui| {
            form_row(ui, LABEL, "Name", "", |ui| ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(f32::INFINITY)));
            form_row(ui, LABEL, "Neigung", "Nur dort platzieren, wo die Neigung des Terrains dazwischen liegt", |ui| {
                let w = field_width(ui, 2, 24.0);
                ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(&mut p.slope.0).range(0.0..=90.0).suffix(" °").max_decimals(1));
                ui.label("bis");
                ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(&mut p.slope.1).range(0.0..=90.0).suffix(" °").max_decimals(1));
            });
            form_row(ui, LABEL, "Startwert", "Bestimmt die zufällige Verteilung. Dieselbe Zahl ergibt an derselben Stelle immer dasselbe Ergebnis.", |ui| {
                let w = field_width(ui, 1, 36.0);
                ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(&mut p.seed));
                if ui.button(icons::DICE_FIVE).on_hover_text("Neu würfeln").clicked() {
                    p.seed = ((ui.input(|i| i.time) * 1e5) as u32 ^ p.seed.rotate_left(7)) % 100_000;
                }
            });
        });
        for k in Kind::ALL {
            ui.add_space(4.0);
            items(ui, &mut thumbs, p, k, foliage, o, theme, &mut kind);
        }
    });
    st.thumbs = thumbs;
    st.kind = kind;
    if !shown {
        nothing_to_edit(ui, brush, o);
    }
    if masks && shown {
        ui.add_space(4.0);
        script_group(ui, st, brush, o, theme);
    }
    ui.add_space(4.0);
    brush_group(ui, brush, masks, theme);
}

/// Wie die gewählte Regel ihre Maske füllt: nach Prozenten oder mit eigenem Python-Skript.
fn script_group(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let selected = brush.procedural.rule;
    let rules = brush.procedural.rules(&o.map);
    let Some(i) = rules.len().checked_sub(1).map(|last| last.min(selected)) else { return };
    let mut rule = match &st.draft {
        Some((at, r)) if *at == i => r.clone(),
        _ => rules[i].clone(),
    };
    let before = rule.python.clone();
    let short = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();
    const STANDARD: &str = "Nach Prozenten (Standard)";
    group(ui, theme, "Verteilung", |ui| {
        let hint = "Standard füllt die Maske nach den Prozenten oben. Ein eigenes Python-Skript bekommt Maske und Zusammenstellung und platziert, was du willst. Im GIANTS Editor gilt immer der Standard.";
        form_row(ui, LABEL, "Skript", hint, |ui| {
            let text = before.as_deref().map_or(STANDARD.into(), short);
            let width = field_width(ui, 1, if before.is_some() { 110.0 } else { 0.0 });
            egui::ComboBox::from_id_salt("procedural-script").width(width).truncate().selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut rule.python, None, STANDARD);
                for f in crate::procedural::scripts(&o.map) {
                    ui.selectable_value(&mut rule.python, Some(f.clone()), short(&f));
                }
                ui.separator();
                if ui.button(format!("{} Neues Skript", icons::PLUS)).clicked() {
                    match crate::procedural::new_script(&o.map, &rule.preset.name) {
                        Ok(f) => {
                            open_script(brush, o, &f);
                            rule.python = Some(f);
                        }
                        Err(e) => brush.message.fail(e),
                    }
                }
            });
            if let Some(f) = &before {
                if ui.button(format!("{} Bearbeiten", icons::PENCIL_SIMPLE)).on_hover_text(f).clicked() {
                    open_script(brush, o, f);
                }
            }
        });
        if rule.python.is_some() {
            ui.label(RichText::new("Läuft bei „Regeln ausführen“, nicht schon beim Malen der Maske.").weak());
        }
    });
    if rule.python != before {
        st.draft = None;
        if let Err(e) = o.map.set_placement_rule(Some(i), &rule) {
            brush.message.fail(e.to_string());
        }
    }
}

/// Öffnet ein Skript im Texteditor. Nicht über die Dateizuordnung: `.py` würde sonst ausgeführt.
fn open_script(brush: &mut BrushState, o: &OpenMap, file: &str) {
    let path = crate::file_dialog::native_dir(&o.map.resolve_path(file));
    if !crate::background::blocked("Texteditor") {
        if let Err(e) = std::process::Command::new("notepad.exe").arg(&path).spawn() {
            brush.message.fail(format!("Texteditor: {e}"));
            return;
        }
    }
    brush.message.ok(format!("Skript: {}", path.display()));
}

fn nothing_to_edit(ui: &mut egui::Ui, brush: &mut BrushState, o: &OpenMap) {
    let i = brush.procedural.rule;
    let text = match brush.procedural.rules(&o.map).get(i) {
        Some(r) => match &r.script {
            RuleScript::ClearFoliage => format!("Diese Regel löscht die Foliage in der Maske „{}“.", r.mask),
            RuleScript::ClearAll => format!("Diese Regel löscht Foliage und platzierte Objekte in der Maske „{}“.", r.mask),
            RuleScript::GeOnly(s) => format!("Diese Regel führt das Skript {s} aus. Das kann nur der GIANTS Editor, Better GE überspringt sie."),
            RuleScript::Scatter => "Eine Nebenregel des GIANTS Editors. Sie läuft nur dort, als Kind einer anderen Regel.".into(),
        },
        None if brush.cfg.procedural.mode == Mode::Masks => "Lege links eine Maske an und füge ihr eine Regel hinzu.".into(),
        None => "Lege links mit + ein Preset an.".into(),
    };
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.label(RichText::new(text).weak());
        ui.add_space(24.0);
    });
}

/// Breite von `n` gleichen Feldern neben `rest` Pixeln fester Elemente.
fn field_width(ui: &egui::Ui, n: usize, rest: f32) -> f32 {
    let gaps = ui.spacing().item_spacing.x * if n > 1 { n as f32 } else { 1.0 };
    ((ui.available_width() - rest - gaps) / n as f32).max(40.0)
}

/// Gruppe einer Art: Dichte, Flecken und die Kacheln mit ihren Anteilen.
#[allow(clippy::too_many_arguments)]
fn items(ui: &mut egui::Ui, thumbs: &mut Thumbs, p: &mut Preset, kind: Kind, foliage: &[FoliageEntry], o: &OpenMap, theme: &Theme, catalog: &mut Option<Kind>) {
    group(ui, theme, kind.label(), |ui| {
        let list: Vec<usize> = p.of(kind).map(|(i, _)| i).collect();
        if !list.is_empty() {
            form_row(ui, LABEL, "Dichte", density_hint(kind), |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
                ui.add(egui::Slider::new(&mut p.density[kind as usize], 0.0..=100.0).suffix(" %").max_decimals(0));
            });
            form_row(ui, LABEL, "Flecken", "Größe zusammenhängender Flecken einer Sorte in m. 0 mischt alles gleichmäßig.", |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
                ui.add(egui::Slider::new(&mut p.patch[kind as usize], 0.0..=50.0).suffix(" m").max_decimals(1));
            });
        }
        let (mut remove, mut percent, mut equalize) = (None, None, false);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for &i in &list {
                item(ui, thumbs, p, i, foliage, o, theme, &mut remove, &mut percent, &mut equalize);
            }
            let size = vec2(ITEM_WIDTH, if list.is_empty() { 44.0 } else { item_height(ui, kind) });
            let add = egui::Button::new(RichText::new(format!("{} Hinzufügen", icons::PLUS)).weak()).min_size(size);
            if ui.add(add).on_hover_text("Rechts im Katalog auswählen").clicked() {
                *catalog = Some(kind);
            }
        });
        if let Some((i, v)) = percent {
            p.set_percent(i, v);
        }
        if equalize {
            p.equalize(kind);
        }
        if let Some(i) = remove {
            p.remove(i);
        }
    });
}

fn density_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Tree => "Wie viele der freien Plätze besetzt werden. Wie eng die Plätze liegen, bestimmt der Abstand der Bäume.",
        _ => "Wie viel der gemalten Fläche belegt wird",
    }
}

fn item_height(ui: &egui::Ui, kind: Kind) -> f32 {
    let rows = if kind == Kind::Tree { 2.0 } else { 1.0 };
    IMAGE + 42.0 + rows * (ui.spacing().interact_size.y + 4.0)
}

#[allow(clippy::too_many_arguments)]
fn item(
    ui: &mut egui::Ui, thumbs: &mut Thumbs, p: &mut Preset, i: usize, foliage: &[FoliageEntry], o: &OpenMap, theme: &Theme, remove: &mut Option<usize>,
    percent: &mut Option<(usize, f32)>, equalize: &mut bool,
) {
    let kind = p.items[i].source.kind();
    let alone = p.of(kind).count() == 1;
    let (rect, resp) = ui.allocate_exact_size(vec2(ITEM_WIDTH, item_height(ui, kind)), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Eigenes Ui: `put` würde sonst die Zeile der Kacheln verschieben.
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("procedural-item", i)));
    let it = &mut p.items[i];
    let (title, hint) = names(&it.source, foliage);
    ui.painter().rect(rect, theme.compact_radius(), theme.bg_panel.c(), egui::Stroke::new(1.0, theme.border.c()), egui::StrokeKind::Inside);
    let image = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 6.0 + IMAGE / 2.0), egui::Vec2::splat(IMAGE));
    paint_thumb(ui, image, thumb(ui.ctx(), thumbs, &it.source, foliage, o), kind, theme);
    // Anteil als Balken unter dem Bild
    let track = egui::Rect::from_min_size(egui::pos2(rect.left() + 6.0, image.bottom() + 3.0), vec2(rect.width() - 12.0, 3.0));
    ui.painter().rect_filled(track, 1.5, theme.border.c());
    ui.painter().rect_filled(egui::Rect::from_min_size(track.min, vec2(track.width() * (it.percent / 100.0).clamp(0.0, 1.0), 3.0)), 1.5, theme.accent.c());
    caption(ui, egui::Rect::from_min_size(egui::pos2(rect.left() + 4.0, track.bottom() + 3.0), vec2(rect.width() - 8.0, 28.0)), &title, theme);

    let h = ui.spacing().interact_size.y;
    let field = |row: f32| egui::Rect::from_min_size(egui::pos2(rect.left() + 6.0, rect.bottom() - 5.0 - (row + 1.0) * h - row * 4.0), vec2(rect.width() - 12.0, h));
    let rows = if kind == Kind::Tree { 1.0 } else { 0.0 };
    let mut v = it.percent;
    let hint_percent = "Anteil innerhalb dieser Gruppe. Die anderen Anteile passen sich an, zusammen sind es immer 100 %.";
    let drag = egui::DragValue::new(&mut v).range(0.0..=100.0).speed(0.5).max_decimals(0).suffix(" %");
    if ui.add_enabled_ui(!alone, |ui| ui.put(field(rows), drag)).inner.on_hover_text(hint_percent).changed() {
        *percent = Some((i, v));
    }
    if kind == Kind::Tree {
        ui.put(field(0.0), egui::DragValue::new(&mut it.spacing).range(0.2..=100.0).speed(0.1).max_decimals(1).prefix("Abstand ").suffix(" m"))
            .on_hover_text("Mindestabstand zwischen zwei gleichen Objekten. Zwischen verschiedenen gilt der Mittelwert ihrer Abstände.");
    }
    let resp = resp.on_hover_text(format!("{hint}\n\nRechtsklick: mehr"));
    if resp.hovered() || ui.rect_contains_pointer(rect) {
        let x = egui::Rect::from_min_size(egui::pos2(rect.right() - 23.0, rect.top() + 3.0), vec2(20.0, 20.0));
        if ui.put(x, egui::Button::new(RichText::new(icons::X).small())).on_hover_text("Entfernen").clicked() {
            *remove = Some(i);
        }
    }
    resp.context_menu(|ui| {
        if kind == Kind::Tree {
            ui.horizontal(|ui| {
                ui.label("Größe");
                ui.add(egui::DragValue::new(&mut it.scale_min).range(0.05..=10.0).speed(0.01).max_decimals(2));
                ui.label("bis");
                ui.add(egui::DragValue::new(&mut it.scale_max).range(0.05..=10.0).speed(0.01).max_decimals(2));
            })
            .response
            .on_hover_text("Zufällige Skalierung, 1 = Originalgröße");
            ui.separator();
        }
        if ui.add_enabled(!alone, egui::Button::new(format!("{} Alle gleich verteilen", icons::EQUALS))).clicked() {
            *equalize = true;
            ui.close();
        }
        if ui.button(format!("{} Entfernen", icons::X)).clicked() {
            *remove = Some(i);
            ui.close();
        }
    });
}

fn brush_group(ui: &mut egui::Ui, brush: &mut BrushState, masks: bool, theme: &Theme) {
    group(ui, theme, "Pinsel", |ui| {
        let pen = &mut brush.cfg.pen;
        let slider = |ui: &mut egui::Ui| ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
        form_row(ui, LABEL, "Größe (m)", "Radius, im Viewport auch mit Strg+Mausrad", |ui| {
            slider(ui);
            ui.add(egui::Slider::new(&mut pen.size, 0.25..=200.0).logarithmic(true).clamping(egui::SliderClamping::Never).max_decimals(1));
        });
        form_row(ui, LABEL, "Härte", "Anteil des Radius mit voller Dichte, nach außen läuft es aus", |ui| {
            slider(ui);
            ui.add(egui::Slider::new(&mut pen.hardness, 0.0..=1.0).max_decimals(2));
        });
        form_row(ui, LABEL, "Form", "", |ui| {
            for s in [PenShape::Round, PenShape::Square] {
                ui.selectable_value(&mut pen.shape, s, s.label());
            }
        });
    });
    ui.add_space(4.0);
    group(ui, theme, "Schützen", |ui| {
        let c = &mut brush.cfg.procedural;
        form_row(ui, LABEL, "Nicht ändern", "Diese Arten lassen Pinsel und Regeln unberührt", |ui| lock_boxes(ui, &mut c.locks));
        ui.checkbox(&mut c.skip_fields, "Felder aussparen").on_hover_text("Nichts auf bearbeiteten Feldboden setzen");
        ui.checkbox(&mut c.use_block_mask, "Blockmaske beachten").on_hover_text("Die Sperren der Map gelten auch für den Pinsel. In den Basegame-Maps ist fast alles gesperrt.");
        if masks {
            ui.checkbox(&mut c.clear_erased, "Beim Radieren der Maske auch das Platzierte entfernen").on_hover_text("Im GE „Unmasked löschen“");
        } else {
            ui.checkbox(&mut c.replace_foliage, "Vorhandene Foliage ersetzen").on_hover_text("Aus: Lücken der Dichte behalten, was vorher dort stand");
        }
        form_row(ui, LABEL, "Zielgruppe", "TransformGroup, in die Bäume und Objekte kommen. Der GE nimmt procGenGroup.", |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.target).hint_text(scene::procedural::TARGET_GROUP).desired_width(f32::INFINITY));
        });
    });
}

// ------------------------------------------------------------------ Rechts

struct Entry {
    source: Source,
    group: String,
    /// Aus der eigenen Liste, lässt sich dort wieder entfernen.
    custom: bool,
}

fn entries(st: &ProceduralPanel, cfg: &ProceduralConfig, kind: Kind, o: &OpenMap) -> Vec<Entry> {
    let entry = |source, group: &str| Entry { source, group: group.to_string(), custom: false };
    match kind {
        Kind::Tree => {
            let own = cfg.custom.iter().map(|f| Entry { source: Source::Tree { file: f.clone() }, group: "Eigene".into(), custom: true });
            own.chain(st.trees.get().iter().flat_map(|t| t.iter()).map(|t| entry(Source::Tree { file: t.file.clone() }, &t.species))).collect()
        }
        Kind::Foliage => {
            let list = st.foliage.get();
            // Phasen ohne Pflanzen („invisible“, abgeerntet) wären unsichtbar.
            let phases = |f: &FoliageEntry| f.states.iter().filter(|s| s.2).map(|s| entry(Source::Foliage { name: f.name.clone(), state: s.0 }, &f.name)).collect::<Vec<_>>();
            list.iter().flat_map(|l| l.iter()).flat_map(phases).collect()
        }
        Kind::Texture => {
            let Some(l) = o.terrain_tex.layers.as_ref() else { return Vec::new() };
            let combined = l.combined.iter().map(|c| entry(Source::Texture { name: c.name.clone() }, "Combined Layers"));
            combined.chain(l.layers.iter().map(|x| entry(Source::Texture { name: x.name.clone() }, "Einzelne Texturen"))).collect()
        }
    }
}

fn catalog(ui: &mut egui::Ui, st: &mut ProceduralPanel, brush: &mut BrushState, o: &mut OpenMap, theme: &Theme) {
    let kind = st.kind.unwrap_or(Kind::Tree);
    let width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
    ui.horizontal(|ui| {
        for (k, label) in [(Kind::Tree, "Bäume"), (Kind::Foliage, "Foliage"), (Kind::Texture, "Texturen")] {
            if ui.add(egui::Button::selectable(k == kind, label).min_size(vec2(width, ui.spacing().interact_size.y + 2.0))).clicked() {
                st.kind = Some(k);
                ui.ctx().request_repaint();
            }
        }
    });
    ui.separator();
    ui.allocate_ui_with_layout(vec2(ui.available_width(), ui.spacing().interact_size.y), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if kind == Kind::Tree && ui.button(format!("{} Eigene i3d…", icons::PLUS)).on_hover_text("Eigene Bäume oder beliebige andere i3ds in den Katalog aufnehmen. Beim Platzieren kopiert Better GE sie neben die Map.").clicked() {
            let dialog = crate::file_dialog::FileDialog::new().set_title("Objekt für die Platzierung wählen").add_filter("I3D", &["i3d"]);
            if let Some(file) = crate::file_dialog::with_dir(dialog, &o.map.base_dir()).pick_file() {
                let file = file.to_string_lossy().replace('\\', "/");
                if !brush.cfg.procedural.custom.contains(&file) {
                    brush.cfg.procedural.custom.push(file);
                }
            }
        }
        ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(format!("{} Suchen", icons::MAGNIFYING_GLASS)).desired_width(f32::INFINITY));
    });
    ui.add_space(2.0);
    let foliage = st.foliage.get();
    let foliage = foliage.as_deref().map_or(&[][..], |v| v);
    let words: Vec<String> = st.search.to_lowercase().split_whitespace().map(String::from).collect();
    let mut list = entries(st, &brush.cfg.procedural, kind, o);
    list.retain(|e| {
        let (title, hint) = names(&e.source, foliage);
        let text = format!("{title} {hint} {}", e.group).to_lowercase();
        words.iter().all(|w| text.contains(w))
    });
    let mut used: Vec<Source> = Vec::new();
    let editable = edit_preset(st, brush, o, |p| used = p.items.iter().map(|i| i.source.clone()).collect());
    let (mut toggle, mut forget) = (None, None);
    egui::ScrollArea::vertical().id_salt(("procedural-catalog", kind)).auto_shrink([false, false]).show(ui, |ui| {
        if list.is_empty() {
            let loading = kind == Kind::Texture && o.terrain_tex.layers.is_none() || kind == Kind::Tree && st.trees.get().is_none() || kind == Kind::Foliage && st.foliage.get().is_none();
            ui.label(RichText::new(if loading { "Wird eingelesen …" } else { "Nichts gefunden" }).weak());
        }
        for part in list.chunk_by(|a, b| a.group == b.group) {
            ui.add_space(4.0);
            ui.label(RichText::new(&part[0].group).strong());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for e in part {
                    let resp = tile(ui, &mut st.thumbs, e, used.contains(&e.source), foliage, o, theme);
                    if resp.clicked() {
                        toggle = Some(e.source.clone());
                    }
                    if e.custom {
                        resp.context_menu(|ui| {
                            if ui.button(format!("{} Aus dem Katalog nehmen", icons::X)).clicked() {
                                forget = Some(e.source.clone());
                                ui.close();
                            }
                        });
                    }
                }
            });
        }
    });
    if let Some(Source::Tree { file }) = forget {
        brush.cfg.procedural.custom.retain(|f| *f != file);
    }
    if let Some(source) = toggle {
        if !editable {
            brush.message.fail("Zuerst links ein Preset oder eine Regel anlegen");
            return;
        }
        edit_preset(st, brush, o, |p| match p.items.iter().position(|i| i.source == source) {
            Some(i) => p.remove(i),
            None => _ = p.add(source),
        });
    }
}

fn tile(ui: &mut egui::Ui, thumbs: &mut Thumbs, e: &Entry, used: bool, foliage: &[FoliageEntry], o: &OpenMap, theme: &Theme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(TILE, egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let (title, hint) = names(&e.source, foliage);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, used, title.replace('\n', " ")));
    let fill = if used {
        theme.selection_fill(theme.bg_panel)
    } else if resp.hovered() {
        theme.widget_hover.c().gamma_multiply(0.6)
    } else {
        theme.bg_input.c().gamma_multiply(0.35)
    };
    ui.painter().rect_filled(rect, theme.compact_radius(), fill);
    let image = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 5.0 + IMAGE / 2.0), egui::Vec2::splat(IMAGE));
    paint_thumb(ui, image, thumb(ui.ctx(), thumbs, &e.source, foliage, o), e.source.kind(), theme);
    if used {
        let c = image.right_top() + vec2(-6.0, 8.0);
        ui.painter().circle_filled(c, 8.0, theme.accent.c());
        ui.painter().text(c, egui::Align2::CENTER_CENTER, icons::CHECK, egui::FontId::proportional(11.0), theme.on_accent());
    }
    // Der Name der Foliage steht schon in der Überschrift.
    let text = title.split_once('\n').map_or(title.as_str(), |t| t.1);
    caption(ui, egui::Rect::from_min_size(egui::pos2(rect.left() + 3.0, image.bottom() + 3.0), vec2(rect.width() - 6.0, 30.0)), text, theme);
    resp.on_hover_text(format!("{hint}\n\nKlicken: {}", if used { "aus der Zusammenstellung nehmen" } else { "hinzufügen" }))
}
