//! Material-Fenster: Standard-Material der ausgewählten Shape wie im GE-Material-Editor
//! (Diffuse Map/Farbe, Gloss Map, Glätte, Metalligkeit, Normal Map, Bump Tiefe, Emissive Map,
//! Alpha Blending, Shading Rate) und Abschnitt „Shader“ (Shader-Datei aus `$data/shaders`, Variation,
//! Shape Instance Material Parameters, Material Parameters, Textures). Alle Änderungen laufen über Commands.
//! Attribut-Zuordnung: `docs/format/i3d-scene.md` (Abschnitt „Materialien“).
//! Dazu: Materialliste ([`list`]), „Mehrere Materialien ersetzen“ ([`replace`]) und Preseter ([`preseter`]).

pub mod list;
pub mod preseter;
pub mod replace;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::math::fmt_g;
use scene::material_replace::{NameMatch, Suggestion};
use scene::{Command, MapDocument, Material, NodeId};

use crate::material_preview::Previews;
use crate::panels::attributes::commit_edit;
use crate::panels::PanelRequest;
use crate::presets::{self, Library, OwnPreset, OwnPresets};
use crate::textures::{GslStatus, MaterialShader, ShaderCache, TexState, TextureManager, DEFAULT_SPECULAR};
use render::assets::shader_xml::{parse_floats, ResolvedParameter, ShaderXml};
use crate::theme::Theme;

/// Standard-Diffuse-Farbe, wenn eine Diffuse Map entfernt wird (GE schreibt meist `0.5 0.5 0.5 1`).
pub use scene::texture_commands;
/// Shading Rates (GE-Auswahl; `1x1` = Attribut fehlt).
pub const SHADING_RATES: [&str; 7] = ["1x1", "1x2", "2x1", "2x2", "2x4", "4x2", "4x4"];

/// Benutzung, gleiche Materialien und Namensvorschläge; nach Änderungen neu berechnet.
#[derive(Default)]
pub struct MaterialIndex {
    revision: Option<u64>,
    /// Stand der Materialtabelle, zu dem `duplicates` gehört.
    resources: Option<u64>,
    usage: scene::material_replace::MaterialUsage,
    duplicates: HashMap<u32, u32>,
    suggestions: HashMap<u32, Option<Suggestion>>,
}

impl MaterialIndex {
    fn refresh(&mut self, map: &MapDocument) {
        self.refresh_usage(map);
        if self.resources == Some(map.resource_revision()) || (self.resources.is_some() && map.in_transaction()) {
            return;
        }
        self.resources = Some(map.resource_revision());
        // leere Materialien (frisch aus Blender) sind alle gleich grau, aber nicht dasselbe Material
        self.duplicates = map.duplicate_materials();
        self.duplicates.retain(|&id, _| map.material(id).is_some_and(|m| !scene::material_replace::is_bare(m)));
    }

    /// Ohne die gleichen Materialien: das Fenster „Material“ zeigt sie nicht.
    fn refresh_usage(&mut self, map: &MapDocument) {
        // während eines Drags (offene Transaktion) ändern sich Werte, aber keine Verweise
        if self.revision == Some(map.node_revision()) || (self.revision.is_some() && map.in_transaction()) {
            return;
        }
        self.revision = Some(map.node_revision());
        self.usage = map.material_usage();
        self.suggestions.clear();
    }

    pub fn users(&self, id: u32) -> &[NodeId] {
        self.usage.users(id)
    }

    fn suggestion(&mut self, map: &MapDocument, id: u32) -> Option<&Suggestion> {
        self.suggestions.entry(id).or_insert_with(|| map.suggest_replacement(id, &HashSet::new())).as_ref()
    }
}

pub struct MaterialState {
    /// Gewähltes Subset (Index in `materialIds`).
    subset: usize,
    last_node: Option<NodeId>,
    /// Aus der Materialliste geöffnetes Material, das nicht zum ausgewählten Objekt gehört.
    pinned: Option<u32>,
    /// Beim nächsten Auswahlwechsel dieses Material zeigen (statt Subset 0).
    want: Option<u32>,
    thumbs: HashMap<(PathBuf, bool), egui::TextureHandle>,
    /// Shader-XMLs (eigener Cache, unabhängig von der GPU).
    shaders: ShaderCache,
    /// Geteilter Editor (GE): Änderungen gelten für das ganze Material statt nur für das ausgewählte Objekt.
    pub shared: bool,
    /// Ausgewählte Shape (Eigentümer bei objektbezogener Bearbeitung).
    target: Option<NodeId>,
    /// Nach einer Änderung (sobald die Transaktion zu ist) auf gleiche Materialien prüfen.
    merge_pending: bool,
    /// Abfrage „zusammenfassen?“: (geändertes Material, gleiches Material).
    merge_prompt: Option<(u32, u32)>,
    index: MaterialIndex,
    previews: Previews,
    list: list::ListState,
    replace: Option<replace::ReplaceDialog>,
    preseter: Option<preseter::Preseter>,
    /// Suche im Dropdown „Ersetzen durch…“.
    replace_search: String,
    /// Beim Ersetzen den Slot-Namen des neuen Materials übernehmen.
    take_slots: bool,
    /// Meldung nach dem Ersetzen mit „Rückgängig“ (Revision, Text).
    note: Option<(u64, String)>,
    /// Ordner der zuletzt gewählten Textur: Startpunkt für leere Texturplätze.
    texture_dir: Option<PathBuf>,
    /// GIANTS-Vorlagen und Brand Colors (beim ersten Bedarf geladen).
    library: Option<(PathBuf, Library)>,
    own: Option<OwnPresets>,
    /// Erkanntes Preset des gezeigten Materials: (materialId, Revision) → (Vorlage, Brand Color).
    recognized: Option<((u32, u64), (Option<String>, Option<String>))>,
}

impl Default for MaterialState {
    fn default() -> Self {
        Self {
            subset: 0,
            last_node: None,
            pinned: None,
            want: None,
            thumbs: HashMap::new(),
            shaders: ShaderCache::default(),
            shared: false,
            target: None,
            merge_pending: false,
            merge_prompt: None,
            index: MaterialIndex::default(),
            previews: Previews::default(),
            list: list::ListState::default(),
            replace: None,
            preseter: None,
            replace_search: String::new(),
            take_slots: true,
            note: None,
            texture_dir: None,
            library: None,
            own: None,
            recognized: None,
        }
    }
}

impl MaterialState {
    /// Nach dem Laden einer anderen Map.
    pub fn reset(&mut self) {
        let old = std::mem::take(self);
        *self = Self {
            shared: old.shared,
            take_slots: old.take_slots,
            texture_dir: old.texture_dir,
            library: old.library,
            own: old.own,
            list: old.list.keep_view(),
            ..Self::default()
        };
    }

    /// Ein Dialog (Ersetzen, Preseter) ist offen: keine Tastenkürzel und Werkzeuge dahinter.
    pub fn dialog_open(&self) -> bool {
        self.replace.is_some() || self.preseter.is_some()
    }

    /// Der Preseter zeigt seine Auswahl im Viewport; die Transaktion dafür bleibt offen, bis er schließt.
    pub fn holds_transaction(&self) -> bool {
        self.preseter.as_ref().is_some_and(|p| p.previewing())
    }

    fn library(&mut self, map: &MapDocument) -> &Library {
        let dir = &map.path_config().data_dir;
        if self.library.as_ref().is_none_or(|(d, _)| d != dir) {
            self.library = Some((dir.clone(), Library::load(dir)));
            self.recognized = None;
        }
        &self.library.as_ref().expect("geladen").1
    }

    fn own(&mut self) -> &mut OwnPresets {
        self.own.get_or_insert_with(|| OwnPresets::load(OwnPresets::default_path()))
    }

    /// Material aus der Liste zeigen: gehört es zum ausgewählten Objekt, dessen Subset, sonst für sich.
    fn open(&mut self, map: &MapDocument, id: u32) {
        let ids = selected_shape(map).map(|(_, ids)| ids).unwrap_or_default();
        match ids.iter().position(|&i| i == id) {
            Some(i) => (self.subset, self.pinned) = (i, None),
            None => self.pinned = Some(id),
        }
    }

    /// Alle Objekte mit diesem Material auswählen; das Material bleibt im Fenster.
    fn select_users(&mut self, map: &mut MapDocument, id: u32) {
        let nodes: Vec<NodeId> = self.index.users(id).iter().copied().filter(|&n| map.is_node(n)).collect();
        if nodes.is_empty() {
            tracing::warn!("Kein Objekt im Scenegraph benutzt materialId {id}");
            return;
        }
        self.want = Some(id);
        self.last_node = None;
        map.selection.set(nodes);
    }

    fn save_own(&mut self, map: &MapDocument, m: &Material) {
        match self.own().add(OwnPreset::capture(map, m, m.name.clone())) {
            Ok(name) => tracing::info!(success = true, "Eigenes Material-Preset „{name}“ gespeichert"),
            Err(e) => tracing::error!("Preset nicht gespeichert: {e}"),
        }
    }

    /// Dialoge, unabhängig davon, welche Fenster offen sind.
    pub fn dialogs(&mut self, ctx: &egui::Context, map: &mut MapDocument, textures: Option<&TextureManager>, theme: &Theme) {
        if self.dialog_open() {
            self.index.refresh(map);
        }
        if let Some(mut d) = self.replace.take() {
            if d.show(ctx, self, map, textures, theme) {
                self.replace = Some(d);
            }
        }
        if let Some(mut p) = self.preseter.take() {
            if p.show(ctx, self, map, textures, theme) {
                self.preseter = Some(p);
            }
        }
    }
}

/// Ausgewählte Shape mit ihren Materialien.
fn selected_shape(map: &MapDocument) -> Option<(NodeId, Vec<u32>)> {
    map.selection.primary().filter(|&n| map.is_node(n)).and_then(|n| map.render_instance(n).map(|r| (n, r.material_ids))).filter(|(_, ids)| !ids.is_empty())
}

fn objects(n: usize) -> String {
    if n == 1 { "1 Objekt".into() } else { format!("{n} Objekte") }
}

/// Zeile mit Vorschaukugel, Name und Id über die ganze Breite.
struct Row<'a> {
    m: &'a Material,
    selected: bool,
    /// Vor der Kugel (Subset-Nummer).
    lead: Option<String>,
    /// Hinter dem Namen.
    note: Option<(String, egui::Color32)>,
}

impl Row<'_> {
    fn show(self, ui: &mut egui::Ui, previews: &mut Previews, map: &MapDocument, textures: Option<&TextureManager>, theme: &Theme, height: f32) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        row_background(ui, rect, &resp, self.selected, theme);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let mut x = rect.left() + 6.0;
        if let Some(lead) = self.lead {
            painter.text(egui::pos2(x + 16.0, rect.center().y), egui::Align2::RIGHT_CENTER, lead, font.clone(), theme.text_weak.c());
            x += 22.0;
        }
        let size = (height - 4.0).min(24.0);
        let id = previews.ball(ui.ctx(), &crate::material_preview::Look::of(map, self.m, textures));
        let ball = egui::Rect::from_center_size(egui::pos2(x + size / 2.0, rect.center().y), egui::vec2(size, size));
        painter.image(id, ball, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        x += size + 7.0;
        let right = painter.text(egui::pos2(rect.right() - 6.0, rect.center().y), egui::Align2::RIGHT_CENTER, self.m.material_id, font.clone(), theme.text_weak.c()).left();
        let name = elided(ui, &self.m.name, &font, theme.text.c(), (right - 8.0 - x).max(10.0));
        let w = name.size().x;
        painter.galley(egui::pos2(x, rect.center().y - name.size().y / 2.0), name, theme.text.c());
        x += w + 8.0;
        if let Some((note, color)) = self.note.filter(|_| right - 8.0 - x > 30.0) {
            let g = elided(ui, &note, &font, color, right - 8.0 - x);
            painter.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
        }
        let label = format!("{} (ID {})", self.m.name, self.m.material_id);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, self.selected, &label));
        resp
    }
}

fn row_background(ui: &egui::Ui, rect: egui::Rect, resp: &egui::Response, selected: bool, theme: &Theme) {
    let fill = if selected {
        theme.selection_fill(theme.bg_panel)
    } else if resp.hovered() {
        theme.widget_hover.c().gamma_multiply(0.6)
    } else {
        return;
    };
    ui.painter().rect_filled(rect, theme.compact_radius(), fill);
}

/// Einzeiliger Text, am Ende gekürzt.
fn elided(ui: &egui::Ui, text: &str, font: &egui::FontId, color: egui::Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font.clone(), color);
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, ..Default::default() };
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Hinweis zu einem Namensvorschlag.
fn suggestion_text(map: &MapDocument, s: &Suggestion) -> String {
    let name = s.materials.first().and_then(|&id| map.material(id)).map_or_else(String::new, |m| m.name.clone());
    match (s.kind, s.materials.len()) {
        (NameMatch::Similar, _) => format!("Ähnlich wie {name}"),
        (_, 1) => format!("Passt zu {name}"),
        (_, n) => format!("Passt zu {name}, {n}-mal vorhanden"),
    }
}

fn run<T>(r: Result<T, scene::SceneError>) {
    if let Err(e) = r {
        tracing::error!("{e}");
    }
}

/// Texturplätze wie im GE-Material-Editor: (Tag, Beschriftung, sRGB).
const SLOTS: [(&str, &str, bool); 4] =
    [("Texture", "Diffuse Map", true), ("Glossmap", "Gloss Map", false), ("Normalmap", "Normal Map", false), ("Emissivemap", "Emissive Map", true)];

pub fn fmt_floats(v: &[f32]) -> String {
    v.iter().map(|&f| fmt_g(f)).collect::<Vec<_>>().join(" ")
}

pub fn ui(
    ui: &mut egui::Ui,
    st: &mut MaterialState,
    map: Option<&mut MapDocument>,
    textures: Option<&TextureManager>,
    theme: &Theme,
    requests: &mut Vec<PanelRequest>,
) {
    let weak = theme.text_weak.c();
    let Some(map) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine I3D geladen").color(weak));
        return;
    };
    let shape = selected_shape(map);
    let node = shape.as_ref().map(|s| s.0);
    if st.last_node != node {
        st.last_node = node;
        let want = st.want.take();
        let ids = shape.as_ref().map_or(&[][..], |s| &s.1);
        st.subset = want.and_then(|w| ids.iter().position(|&i| i == w)).unwrap_or(0);
        st.pinned = None;
    }
    st.pinned = st.pinned.filter(|&id| map.material(id).is_some());
    if st.pinned.is_none() && shape.is_none() {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine Shape mit Material ausgewählt").color(weak));
        if ui.button(format!("{} Materialliste öffnen", icons::SWATCHES)).clicked() {
            requests.push(PanelRequest::ShowTab(crate::workspace::Tab::MaterialList));
        }
        return;
    }
    st.index.refresh_usage(map);
    let (owner, ids) = match (&shape, st.pinned) {
        (Some((n, ids)), None) => (Some(*n), ids.clone()),
        (_, pinned) => (None, pinned.into_iter().collect()),
    };
    let subset = if owner.is_some() {
        st.subset = st.subset.min(ids.len() - 1);
        st.subset
    } else {
        0
    };
    st.target = owner;
    let cur = ids[subset];
    if st.merge_pending && map.transaction_len().is_none() {
        st.merge_pending = false;
        st.merge_prompt = map.identical_material(cur).map(|other| (cur, other));
    }
    merge_dialog(ui.ctx(), st, map);

    egui::ScrollArea::vertical().id_salt("material").auto_shrink([false, false]).show(ui, |ui| {
        let shape_id = owner.and_then(|n| map.shape_id(n));
        let found = map.material(cur).cloned();
        if let Some(m) = &found {
            header(ui, st, map, m, owner, textures, theme);
        }
        match owner {
            Some(node) if ids.len() > 1 || found.is_none() => subset_list(ui, st, map, node, &ids, shape_id, textures, theme),
            None => {
                if let Some((node, _)) = &shape {
                    let back = egui::Button::new(format!("{} Zurück zu {}", icons::ARROW_LEFT, map.name(*node))).truncate();
                    if ui.add(back).on_hover_text("Dieses Material ist aus der Materialliste geöffnet und gehört nicht zum ausgewählten Objekt").clicked() {
                        st.pinned = None;
                    }
                }
            }
            _ => {}
        }
        let Some(m) = found else {
            ui.label(RichText::new(format!("materialId {cur} nicht gefunden")).color(theme.error.c()));
            return;
        };
        // kann sich durch Ersetzen gerade geändert haben
        if map.material(cur).is_none_or(|x| x.node != m.node) {
            ui.ctx().request_repaint();
            return;
        }
        scope_ui(ui, st, map, &m, owner, theme);
        preset_line(ui, st, map, &m, theme);
        ui.add_space(4.0);
        ui.separator();
        material_grid(ui, st, map, &m, shape_id.map(|id| (id, subset)), textures, theme);
        ui.add_space(8.0);
        shader_ui(ui, st, map, owner, subset as u32, &m, textures, theme);
    });
}

/// Kugel, Name, Id, Benutzung und die Aktionen für das ganze Material.
fn header(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, m: &Material, owner: Option<NodeId>, textures: Option<&TextureManager>, theme: &Theme) {
    let weak = theme.text_weak.c();
    let users = st.index.users(m.material_id).len();
    ui.horizontal(|ui| {
        st.previews.show(ui, map, m, textures, 54.0);
        ui.vertical(|ui| {
            let width = ui.available_width() - 12.0;
            if let Some(v) = commit_edit(ui, ui.id().with(("mat-name", m.node)), &m.name, width) {
                run(map.execute(Command::SetAttribute { node: m.node, name: "name".into(), value: Some(v) }));
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("ID").color(weak)).on_hover_text("materialId in dieser I3D");
                ui.label(RichText::new(m.material_id.to_string()).monospace());
                ui.label(RichText::new(if users == 0 { "· nicht benutzt".into() } else { format!("· {}", objects(users)) }).color(weak));
                if users > 0 && ui.small_button(format!("{} Auswählen", icons::CURSOR_CLICK)).on_hover_text("Alle Objekte mit diesem Material auswählen").clicked() {
                    st.select_users(map, m.material_id);
                }
            });
        });
    });
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let replace = ui
            .button(format!("Ersetzen durch… {}", icons::CARET_DOWN))
            .on_hover_text("Dieses Material durch ein vorhandenes ersetzen. Die Objekte benutzen danach dessen materialId.");
        if replace.clicked() {
            st.replace_search.clear();
        }
        egui::Popup::menu(&replace).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).layout(egui::Layout::top_down(egui::Align::Min)).width(340.0).show(|ui| {
            replace_popup(ui, st, map, m, owner, textures, theme);
        });
        if ui.button(format!("{} Preset…", icons::LIGHTNING)).on_hover_text("GIANTS-Vorlagen, Brand Colors und eigene Presets").clicked() {
            let only = if st.shared { None } else { owner };
            st.preseter = Some(preseter::Preseter::new(vec![m.material_id], only));
        }
        let complete = ui
            .add_enabled(m.diffuse_file.is_some(), egui::Button::new(format!("{} Autocomplete", icons::MAGIC_WAND)))
            .on_hover_text(COMPLETE_HINT)
            .on_disabled_hover_text("Zuerst eine Diffuse Map zuweisen");
        if complete.clicked() {
            autocomplete(st, map, m);
        }
        if ui.button(icons::BOOKMARK_SIMPLE).on_hover_text("Als eigenes Preset speichern").clicked() {
            st.save_own(map, m);
        }
        let shared_by_others = owner.is_some() && users > 1;
        let copy = ui
            .add_enabled(shared_by_others, egui::Button::new(icons::COPY))
            .on_hover_text("Eigene Kopie mit neuer materialId für dieses Objekt")
            .on_disabled_hover_text(if owner.is_some() { "Nur dieses Objekt benutzt das Material" } else { "Erst ein Objekt auswählen" });
        if let (true, Some(owner)) = (copy.clicked(), owner) {
            match map.isolate_material(owner, m.material_id) {
                Ok(id) => tracing::info!(success = true, "„{}“ für {} kopiert (materialId {id})", m.name, map.name(owner)),
                Err(e) => tracing::error!("{e}"),
            }
        }
    });
    if let Some((revision, text)) = &st.note {
        if *revision != map.revision() {
            st.note = None;
        } else {
            let mut undo = false;
            egui::Frame::new().fill(theme.bg_panel.c().lerp_to_gamma(theme.success.c(), 0.14)).corner_radius(theme.control_radius()).inner_margin(6).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        undo = ui.button(format!("{} Rückgängig", icons::ARROW_U_UP_LEFT)).clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(text).color(theme.success.c())).wrap());
                        });
                    });
                });
            });
            if undo {
                map.undo();
                st.note = None;
            }
        }
    }
}

const COMPLETE_HINT: &str = "Sucht zur gesetzten Diffuse Map automatisch die passende Normal und Specular Map im selben Ordner, z. B. wood_normal und \
    wood_specular zu wood_diffuse. Findet sich keine, wird die Standardtextur des Spiels gesetzt. Eigene Maps, die schon zugewiesen sind, bleiben.";

/// Normal und Gloss Map zur Diffuse Map ergänzen, ein Undo-Schritt.
fn autocomplete(st: &mut MaterialState, map: &mut MapDocument, m: &Material) {
    let maps = match map.complete_maps(m.material_id) {
        Ok(maps) => maps,
        Err(e) => return tracing::error!("Autocomplete: {e}"),
    };
    let text = if maps.is_empty() {
        "Normal und Specular Map sind schon gesetzt".into()
    } else {
        let label = |slot| if slot == "Normalmap" { "Normal" } else { "Specular" };
        let list: Vec<String> = maps.iter().map(|c| format!("{}: {}", label(c.slot), if c.fallback { "Standard" } else { c.filename.rsplit(['/', '\\']).next().unwrap_or_default() })).collect();
        list.join(" · ")
    };
    let changed = !maps.is_empty();
    edit_now(st, map, m, "Autocomplete", maps.into_iter().flat_map(|c| texture_commands(m, c.slot, Some(c.filename))));
    tracing::info!(success = true, "Autocomplete „{}“: {text}", m.name);
    if changed {
        st.note = Some((map.revision(), text));
    }
}

/// Dropdown „Ersetzen durch…“: vorhandenes Material wählen; ein Klick ersetzt.
fn replace_popup(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, m: &Material, owner: Option<NodeId>, textures: Option<&TextureManager>, theme: &Theme) {
    let edit = ui.add(egui::TextEdit::singleline(&mut st.replace_search).hint_text("Vorhandenes Material, ID oder Shader").desired_width(f32::INFINITY));
    if !ui.memory(|mem| mem.focused().is_some()) {
        edit.request_focus();
    }
    let hits = st.index.suggestion(map, m.material_id).cloned();
    let hit = |id: u32| hits.as_ref().filter(|s| s.materials.contains(&id)).map(|s| s.kind);
    let mut choices: Vec<&Material> =
        map.materials().iter().filter(|x| x.material_id != m.material_id && material_matches(map, x, &st.replace_search)).collect();
    choices.sort_by_key(|x| (hit(x.material_id).is_none(), scene::material_replace::is_bare(x)));
    let mut picked = None;
    let row_h = 27.0;
    egui::ScrollArea::vertical().id_salt("replace-choices").max_height(8.0 * row_h).auto_shrink([false, true]).show_rows(ui, row_h, choices.len(), |ui, range| {
        for x in &choices[range] {
            let note = hit(x.material_id).map(|k| (if k == NameMatch::Similar { "ähnlicher Name" } else { "gleicher Name" }.to_string(), theme.success.c()));
            let row = Row { m: x, selected: false, lead: None, note };
            if row.show(ui, &mut st.previews, map, textures, theme, row_h).clicked() {
                picked = Some(x.material_id);
            }
        }
    });
    if choices.is_empty() {
        ui.label(RichText::new("Kein Material gefunden").color(theme.text_weak.c()));
    }
    ui.separator();
    let users = st.index.users(m.material_id).len();
    let all = scope_buttons(ui, st, map, owner, users);
    ui.checkbox(&mut st.take_slots, "Slot-Namen übernehmen")
        .on_hover_text("Die ersetzten Subsets bekommen den Material-Slot-Namen des neuen Materials, wenn es einen hat.
Fahrzeug-XMLs sprechen Materialien darüber an.");
    let hint = match owner.filter(|_| !all) {
        Some(o) => format!("Nur {} wechselt, „{}“ bleibt erhalten.", map.name(o), m.name),
        None => format!("{} danach das gewählte Material mit dessen ID. „{}“ wird gelöscht.", if users == 1 { "1 Objekt benutzt".into() } else { format!("{users} Objekte benutzen") }, m.name),
    };
    ui.add(egui::Label::new(RichText::new(hint).small().color(theme.text_weak.c())).wrap());
    if let Some(into) = picked {
        let name = map.material(into).map_or_else(String::new, |x| x.name.clone());
        let result = match owner.filter(|_| !all) {
            Some(o) => map.replace_subset_material(o, st.subset, into, st.take_slots),
            None => map.replace_materials(&[(m.material_id, into)], st.take_slots).map(|_| ()),
        };
        match result {
            Ok(()) => {
                if st.pinned.is_some() {
                    st.pinned = Some(into);
                }
                let text = format!("„{}“ (ID {}) durch „{name}“ (ID {into}) ersetzt", m.name, m.material_id);
                tracing::info!(success = true, "{text}");
                st.note = Some((map.revision(), text));
            }
            Err(e) => tracing::error!("Ersetzen fehlgeschlagen: {e}"),
        }
        ui.close();
    }
}

/// Suche über Name, Id und Shader-Datei.
fn material_matches(map: &MapDocument, m: &Material, search: &str) -> bool {
    let q = search.trim();
    q.is_empty() || q.parse() == Ok(m.material_id) || presets::matches(&format!("{} {}", m.name, shader_name(map, m)), q)
}

/// Shader-Datei ohne Ordner und Endung (leer: Standard).
fn shader_name(map: &MapDocument, m: &Material) -> String {
    m.custom_shader_file
        .and_then(|f| map.file(f))
        .and_then(|f| Path::new(&f.filename).file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

/// Materialien des ausgewählten Objekts (Subsets).
#[allow(clippy::too_many_arguments)]
fn subset_list(ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, node: NodeId, ids: &[u32], shape_id: Option<u32>, textures: Option<&TextureManager>, theme: &Theme) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Materialien von {}", map.name(node))).strong());
        ui.label(RichText::new(ids.len().to_string()).color(theme.text_weak.c()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Alle ersetzen…").on_hover_text("Alle Materialien dieses Objekts auf einmal durch vorhandene ersetzen").clicked() {
                st.replace = Some(replace::ReplaceDialog::new(replace::Source::Selection));
            }
        });
    });
    let row_h = 25.0;
    egui::Frame::new().fill(theme.bg_input.c()).corner_radius(theme.control_radius()).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        egui::ScrollArea::vertical().id_salt(("material-subsets", node)).max_height(6.5 * row_h).auto_shrink([false, true]).show_rows(ui, row_h, ids.len(), |ui, range| {
            for i in range {
                let slot = shape_id.and_then(|id| map.material_slot_name(id, i)).filter(|s| !s.is_empty());
                let clicked = match map.material(ids[i]) {
                    Some(m) => {
                        let row = Row { m, selected: i == st.subset, lead: Some(i.to_string()), note: slot.map(|s| (format!("[{s}]"), theme.text_weak.c())) };
                        row.show(ui, &mut st.previews, map, textures, theme, row_h).on_hover_text(format!("Subset {i}: {}", m.name)).clicked()
                    }
                    None => ui.selectable_label(i == st.subset, RichText::new(format!("Subset {i}: materialId {} fehlt", ids[i])).color(theme.error.c())).clicked(),
                };
                if clicked {
                    st.subset = i;
                }
            }
        });
    });
}

/// Umschalter „Alle n Objekte / Nur <Objekt>“; liefert, ob alle gemeint sind.
fn scope_buttons(ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, owner: Option<NodeId>, users: usize) -> bool {
    let all = st.shared || owner.is_none();
    ui.columns(2, |cols| {
        let size = |ui: &egui::Ui| egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let s = size(&cols[0]);
        let text = if users == 1 { "1 Objekt".to_string() } else { format!("Alle {users} Objekte") };
        let r = cols[0].add_sized(s, egui::Button::selectable(all, format!("{} {text}", icons::LINK)).truncate()).on_hover_text(
            "Änderungen gelten für das ganze Material (alle Objekte, die es benutzen), Slot-Name für alle Subsets mit diesem Material.\nIm GIANTS Editor: „Geteilter Editier-Modus“.",
        );
        if r.clicked() {
            st.shared = true;
        }
        let s = size(&cols[1]);
        let name = owner.map_or_else(|| "Nur das Objekt".to_string(), |o| format!("Nur {}", map.name(o)));
        let r = cols[1]
            .add_enabled_ui(owner.is_some(), |ui| ui.add_sized(s, egui::Button::selectable(!all, format!("{} {name}", icons::CUBE)).truncate()))
            .inner
            .on_hover_text("Nur für das ausgewählte Objekt. Benutzen andere Objekte dasselbe Material, bekommt es eine eigene Kopie.")
            .on_disabled_hover_text("Erst ein Objekt mit diesem Material auswählen");
        if r.clicked() {
            st.shared = false;
        }
    });
    st.shared || owner.is_none()
}

fn scope_ui(ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, m: &Material, owner: Option<NodeId>, theme: &Theme) {
    let users = st.index.users(m.material_id).len();
    ui.add_space(4.0);
    ui.label(RichText::new("Änderungen gelten für").strong());
    let all = scope_buttons(ui, st, map, owner, users);
    let hint = match owner.filter(|_| !all) {
        Some(o) if users > 1 => format!("Beim ersten Ändern bekommt {} eine Kopie mit eigener ID.", map.name(o)),
        Some(o) => format!("Nur {} benutzt dieses Material, es entsteht keine Kopie.", map.name(o)),
        None => "Das Material ändert sich überall, wo es benutzt wird.".to_string(),
    };
    ui.add(egui::Label::new(RichText::new(hint).small().color(theme.text_weak.c())).wrap());
}

/// vehicleShader: erkannte Vorlage und Brand Color.
fn preset_line(ui: &mut egui::Ui, st: &mut MaterialState, map: &MapDocument, m: &Material, theme: &Theme) {
    if !presets::has_vehicle_shader(map, m) {
        return;
    }
    let key = (m.material_id, map.node_revision());
    if st.recognized.as_ref().is_none_or(|(k, _)| *k != key) {
        let (t, b) = st.library(map).recognize(map, m);
        st.recognized = Some((key, (t.map(|t| t.name.clone()), b.map(|b| b.name.clone()))));
    }
    let (template, brand) = st.recognized.as_ref().map(|r| r.1.clone()).unwrap_or_default();
    ui.add_space(4.0);
    egui::Frame::new().fill(theme.bg_card.c()).corner_radius(theme.control_radius()).inner_margin(7).show(ui, |ui| {
        ui.horizontal(|ui| {
            if let Some(c) = presets::param_color(&m.custom_parameters) {
                swatch(ui, c, 24.0, theme);
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(RichText::new(template.as_deref().unwrap_or("Eigene Detail-Texturen")).strong()).truncate());
                ui.add(egui::Label::new(RichText::new(brand.as_deref().unwrap_or("keine Brand Color")).small().color(theme.text_weak.c())).truncate());
            })
            .response
            .on_hover_text("Erkannt an Detail-Texturen und Werten des Materials");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Ändern…").clicked() {
                    let only = if st.shared { None } else { st.target };
                    st.preseter = Some(preseter::Preseter::new(vec![m.material_id], only));
                }
            });
        });
    });
}

/// Farbfeld (linear RGB).
fn swatch(ui: &mut egui::Ui, c: [f32; 3], size: f32, theme: &Theme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let fill = egui::Rgba::from_rgb(c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0));
    ui.painter().rect(rect, theme.compact_radius(), fill, egui::Stroke::new(1.0, theme.border.c()), egui::StrokeKind::Inside);
    resp
}

/// `slot`: (shapeId, Subset) der ausgewählten Shape für den Material-Slot-Namen.
#[allow(clippy::too_many_arguments)]
fn material_grid(
    ui: &mut egui::Ui,
    st: &mut MaterialState,
    map: &mut MapDocument,
    m: &Material,
    slot: Option<(u32, usize)>,
    textures: Option<&TextureManager>,
    theme: &Theme,
) {
    let weak = theme.text_weak.c();
    let node = m.node;
    let row_w = (ui.available_width() - 130.0).max(120.0);
    egui::Grid::new(("material-grid", node)).num_columns(2).spacing([12.0, 6.0]).striped(false).show(ui, |ui| {
        ui.label("Slot-Name").on_hover_text(
            "Material-Slot-Name des Subsets (steht in der .i3d.shapes).\nFahrzeug-XMLs sprechen das Material darüber an, z. B. in Konfigurationen:\n<material materialSlotName=\"…\">",
        );
        match slot.and_then(|(id, s)| map.material_slot_name(id, s).map(|n| (id, s, n.to_string()))) {
            Some((id, s, cur)) => {
                if let Some(v) = commit_edit(ui, ui.id().with(("mat-slot", id, s)), &cur, row_w) {
                    if st.shared {
                        match map.set_material_slot_name_for_material(m.material_id, v.trim()) {
                            Ok(n) => tracing::info!("Slot-Name „{}“ für {n} Subsets mit Material „{}“ gesetzt", v.trim(), m.name),
                            Err(e) => tracing::error!("{e}"),
                        }
                    } else {
                        run(map.set_material_slot_name(id, s, v.trim()));
                    }
                }
            }
            None if st.target.is_none() && map.shapes_version() >= 9 => {
                let cur = map.slot_name_of_material(m.material_id).unwrap_or_default();
                if let Some(v) = commit_edit(ui, ui.id().with(("mat-slot-all", m.material_id)), &cur, row_w) {
                    match map.set_material_slot_name_for_material(m.material_id, v.trim()) {
                        Ok(n) => tracing::info!("Slot-Name „{}“ für {n} Subsets mit Material „{}“ gesetzt", v.trim(), m.name),
                        Err(e) => tracing::error!("{e}"),
                    }
                }
            }
            None => {
                ui.label(RichText::new("– (kein Mesh dieser Map oder Shapes-Version < 9)").color(weak));
            }
        }
        ui.end_row();

        for (slot, label, srgb) in SLOTS {
            ui.label(label);
            texture_slot(ui, st, map, m, slot, srgb, textures, theme);
            ui.end_row();
            match slot {
                "Texture" => {
                    ui.label("Diffuse Color");
                    ui.horizontal(|ui| {
                        let c = m.diffuse_color.unwrap_or([0.5, 0.5, 0.5, 1.0]);
                        if m.diffuse_file.is_none() {
                            let mut v = c;
                            let picked = color_from_picker(ui, node, &mut v);
                            let mut changed = false;
                            for (i, ch) in ["R", "G", "B", "A"].iter().enumerate() {
                                changed |= ui.add(egui::DragValue::new(&mut v[i]).range(0.0..=1.0).speed(0.005).max_decimals(4).prefix(format!("{ch} "))).changed();
                            }
                            if changed || picked {
                                edit_drag(st, map, m, "Diffuse Color", Command::SetAttribute { node, name: "diffuseColor".into(), value: Some(fmt_floats(&v)) });
                            }
                        } else {
                            ui.label(RichText::new("(Diffuse Map gesetzt)").color(weak));
                        }
                    });
                    ui.end_row();
                }
                "Glossmap" => {
                    let spec = m.specular_color.unwrap_or(DEFAULT_SPECULAR);
                    let enabled = m.gloss_file.is_none();
                    // mit Gloss Map wirken die Regler nicht – dann ausblenden
                    for (i, name) in [(0usize, "Glätte"), (2, "Metalligkeit")].into_iter().filter(|_| enabled) {
                        ui.label(name);
                        ui.horizontal(|ui| {
                            let mut v = spec[i];
                            let r = ui.add(egui::Slider::new(&mut v, 0.0..=1.0).max_decimals(4));
                            if r.changed() {
                                let mut s = spec;
                                s[i] = v;
                                edit_drag(st, map, m, name, Command::SetAttribute { node, name: "specularColor".into(), value: Some(fmt_floats(&s)) });
                            }
                            if m.specular_color.is_none() {
                                ui.label(RichText::new("(Standard [H])").color(weak));
                            }
                        });
                        ui.end_row();
                    }
                }
                "Normalmap" => {
                    ui.label("Bump Tiefe");
                    ui.horizontal(|ui| {
                        let nm = m.slot_node("Normalmap");
                        let mut v = m.bump_depth.unwrap_or(1.0);
                        let r = ui.add_enabled(nm.is_some(), egui::DragValue::new(&mut v).range(0.0..=10.0).speed(0.01).max_decimals(3));
                        if let (true, Some(nm)) = (r.changed(), nm) {
                            // GE lässt den Standardwert 1 weg [H]
                            let value = ((v - 1.0).abs() > 1e-6).then(|| fmt_g(v));
                            edit_drag(st, map, m, "Bump Tiefe", Command::SetAttribute { node: nm, name: "bumpDepth".into(), value });
                        }
                    });
                    ui.end_row();
                }
                _ => {}
            }
        }

        ui.label("Alpha Blending");
        let mut ab = m.alpha_blending;
        if ui.checkbox(&mut ab, "").changed() {
            edit_now(st, map, m, "Alpha Blending", [Command::SetAttribute { node, name: "alphaBlending".into(), value: ab.then(|| "true".into()) }]);
        }
        ui.end_row();

        ui.label("Refl.");
        let refl = m.textures.iter().find(|t| t.slot == "Reflectionmap").map(|t| t.node);
        let refl_text = refl.map_or("–".to_string(), |r| {
            let d = map.document();
            format!(
                "{} (refractiveIndex {}, bumpScale {})",
                d.get_raw(r, "type").unwrap_or("?"),
                d.get_raw(r, "refractiveIndex").unwrap_or("?"),
                d.get_raw(r, "bumpScale").unwrap_or("?")
            )
        });
        ui.label(RichText::new(refl_text).color(weak));
        ui.end_row();

        ui.label("Shading Rate");
        let cur = m.shading_rate.clone().unwrap_or_else(|| "1x1".into());
        egui::ComboBox::from_id_salt(("shading-rate", node)).selected_text(&cur).show_ui(ui, |ui| {
            for r in SHADING_RATES {
                if ui.selectable_label(cur == r, r).clicked() && cur != r {
                    let value = (r != "1x1").then(|| r.to_string());
                    edit_now(st, map, m, "Shading Rate", [Command::SetAttribute { node, name: "shadingRate".into(), value }]);
                }
            }
        });
        ui.end_row();

    });
}

/// Befehle zum Wechseln des Shaders: `customShaderId` auf die neue Datei; eine Variante, die der neue Shader nicht
/// kennt, wird entfernt. Parameter und Custom-Maps bleiben (nicht passende werden als verwaist angezeigt).
pub fn change_shader_commands(m: &Material, filename: String, new_xml: Option<&ShaderXml>) -> Vec<Command> {
    let node = m.node;
    let mut cmds = vec![Command::SetCustomShader { material: node, filename: Some(filename) }];
    if let Some(v) = &m.custom_shader_variation {
        if new_xml.is_none_or(|x| x.variation(v).is_none()) {
            cmds.push(Command::SetAttribute { node, name: "customShaderVariation".into(), value: None });
        }
    }
    cmds
}

/// Befehle zum Entfernen des Custom-Shaders samt Variante, Parametern und Custom-Maps.
pub fn remove_shader_commands(m: &Material) -> Vec<Command> {
    let node = m.node;
    let mut cmds = vec![Command::SetCustomShader { material: node, filename: None }];
    if m.custom_shader_variation.is_some() {
        cmds.push(Command::SetAttribute { node, name: "customShaderVariation".into(), value: None });
    }
    cmds.extend(m.custom_parameters.iter().map(|(name, _)| Command::SetCustomParameter { material: node, name: name.clone(), value: None }));
    cmds.extend(m.custom_maps.iter().map(|c| Command::SetCustomMap { material: node, name: c.name.clone(), filename: None }));
    cmds
}

/// Wert eines Instanz-Parameters wie GE ihn schreibt: jede Komponente gefolgt von einem Leerzeichen
/// (`yOffset="-0.00832367 "`; bei mehreren Komponenten [H]).
pub fn fmt_instance_value(v: &[f32]) -> String {
    format!("{} ", fmt_shader_values(v))
}

/// GE-Format bevorzugen, aber beim Ändern eines Kanals keinen Nachbarkanal
/// runden und keine präzise XML-Grenze überschreiten.
fn fmt_shader_values(v: &[f32]) -> String {
    v.iter().map(|&f| {
        let s = fmt_g(f);
        if s.parse::<f32>() == Ok(f) { s } else { f.to_string() }
    }).collect::<Vec<_>>().join(" ")
}

/// Wie der Viewport den Shader zeigt: übersetzt, teilweise übersetzt (mit den fehlenden Teilen) oder warum nicht.
fn shader_status(ui: &mut egui::Ui, theme: &Theme, ms: &MaterialShader, status: &GslStatus) {
    let weak = theme.text_weak.c();
    match status {
        GslStatus::Native => {
            ui.label(RichText::new(ms.family.label()).color(weak));
        }
        GslStatus::Full => {
            ui.label(RichText::new("Aus der Shader-XML übersetzt").color(weak));
        }
        GslStatus::Partial(parts) => {
            ui.vertical(|ui| {
                ui.label(RichText::new("Aus der Shader-XML übersetzt, vereinfacht:").color(weak));
                for p in parts {
                    ui.add(egui::Label::new(RichText::new(format!("• {p}")).small().color(weak)).wrap());
                }
            });
        }
        GslStatus::Failed(reason) => {
            ui.vertical(|ui| {
                ui.label("Standardvorschau, Shader nicht übersetzbar:");
                let first = reason.lines().next().unwrap_or_default();
                ui.add(egui::Label::new(RichText::new(first).small().color(theme.error.c())).wrap()).on_hover_text(reason);
            });
        }
    }
}

/// Zwischenüberschrift eines Shader-Abschnitts.
fn section_title(ui: &mut egui::Ui, theme: &Theme, title: &str, count: Option<usize>) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().color(theme.text_strong.c()));
        if let Some(n) = count {
            ui.label(RichText::new(format!("({n})")).color(theme.text_weak.c()));
        }
    });
    ui.separator();
}

/// Eingabefelder für 1–4 Komponenten; `Some` bei Änderung.
/// Farbparameter (`colorScale`, `emitColor`, …): mindestens 3 Komponenten und „color“ im Namen.
pub fn is_color_param(name: &str, comps: usize) -> bool {
    comps >= 3 && name.to_ascii_lowercase().contains("color")
}

/// Kanal einer Parameterkomponente: Buchstabe (z. B. `X`, `R`) und Erklärung aus der Shader-Beschreibung.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub letter: Option<char>,
    pub help: Option<String>,
}

/// Komponentenindex eines Kanalbuchstabens.
fn channel_index(c: char) -> Option<usize> {
    match c {
        'X' | 'R' => Some(0),
        'Y' | 'G' => Some(1),
        'Z' | 'B' => Some(2),
        'W' | 'A' => Some(3),
        _ => None,
    }
}

/// Farbe eines Kanals (X/R rot, Y/G grün, Z/B blau, W/A grau).
pub fn channel_color(c: char) -> egui::Color32 {
    match channel_index(c) {
        Some(0) => egui::Color32::from_rgb(232, 88, 88),
        Some(1) => egui::Color32::from_rgb(96, 196, 96),
        Some(2) => egui::Color32::from_rgb(92, 148, 240),
        _ => egui::Color32::from_rgb(170, 170, 170),
    }
}

/// Kanäle eines Parameters. Der Shader legt sie selbst fest: Zeilen seiner Beschreibung wie `XYZ - Position`,
/// `W - Intensität` oder `RGB - Farbe` beschriften die entsprechenden Komponenten. Ohne solche Zeilen bekommen
/// Farbparameter R G B A, alle anderen keine Buchstaben. Einzelwerte bleiben unbeschriftet (nur Erklärung).
pub fn parameter_channels(name: &str, description: Option<&str>, comps: usize) -> [Channel; 4] {
    let mut out: [Channel; 4] = Default::default();
    let mut found = false;
    for line in description.unwrap_or("").split("\\n").flat_map(|l| l.split('\n')) {
        let line = line.trim();
        let letters: String = line.chars().take_while(|c| "XYZWRGBA".contains(*c)).collect();
        let rest = line[letters.len()..].trim_start();
        let Some(text) = rest.strip_prefix('-').or_else(|| rest.strip_prefix(':')) else { continue };
        let idx: Vec<usize> = letters.chars().filter_map(channel_index).collect();
        // Buchstaben in Reihenfolge, nicht wiederholt, innerhalb der Komponentenanzahl
        if letters.is_empty() || letters.len() > 4 || idx.windows(2).any(|w| w[1] <= w[0]) || idx.iter().any(|&i| i >= comps.max(1)) {
            continue;
        }
        found = true;
        for (c, i) in letters.chars().zip(idx) {
            out[i] = Channel { letter: Some(c), help: Some(format!("{letters} – {}", text.trim())) };
        }
    }
    if !found && is_color_param(name, comps) {
        for (i, c) in "RGBA".chars().enumerate() {
            out[i].letter = Some(c);
        }
    }
    if comps <= 1 {
        out[0].letter = None;
    }
    out
}

/// Breiten der festen Spalten, damit die Felder aller Parameter untereinander stehen.
const SWATCH_W: f32 = 34.0;
const CHANNEL_W: f32 = 11.0;
const FIELD_W: f32 = 62.0;

type Limits = (f32, f32);
const UNBOUNDED: Limits = (f32::NEG_INFINITY, f32::INFINITY);

/// Ein einzelner Grenzwert gilt für alle Kanäle. Fehlerhafte Einträge dürfen
/// die Zuordnung der folgenden Komponenten nicht verschieben.
fn component_limits(min: Option<&str>, max: Option<&str>, default: Option<&str>, i: usize) -> Limits {
    let read = |s: &str| {
        let mut parts = s.split_ascii_whitespace();
        let first = parts.next()?;
        let token = if i == 0 || parts.clone().next().is_none() { first } else { parts.nth(i - 1)? };
        token.parse::<f32>().ok().filter(|v| v.is_finite())
    };
    if min.is_none() && max.is_none() && default.and_then(read).is_some_and(|v| (0.0..=1.0).contains(&v)) {
        return (0.0, 1.0);
    }
    let lo = min.and_then(read).unwrap_or(f32::NEG_INFINITY);
    let hi = max.and_then(read).unwrap_or(f32::INFINITY);
    if lo <= hi { (lo, hi) } else { UNBOUNDED }
}

fn parameter_limits(xml: &ShaderXml, p: &ResolvedParameter) -> [Limits; 4] {
    let Some(x) = xml.parameter(&p.name) else { return [UNBOUNDED; 4] };
    std::array::from_fn(|i| component_limits(x.min_value.as_deref(), x.max_value.as_deref(), p.default_value.as_deref(), i))
}

fn edited_components(original: [f32; 4], mut edited: [f32; 4], limits: [Limits; 4]) -> Option<[f32; 4]> {
    let mut changed = false;
    for (i, v) in edited.iter_mut().enumerate() {
        if !v.is_finite() {
            *v = original[i];
        } else if *v != original[i] {
            *v = v.clamp(limits[i].0, limits[i].1);
            changed |= *v != original[i];
        }
    }
    changed.then_some(edited)
}

/// Eingabefelder für 1–4 Komponenten in festen Spalten: vorne der Farbwähler (nur wenn die Kanäle R G B sind, sonst
/// bleibt der Platz frei), jede Komponente mit Platz für ihren Kanalbuchstaben (farbig unterstrichen, Erklärung als
/// Tooltip). `Some` bei Änderung.
fn components_edit(ui: &mut egui::Ui, channels: &[Channel; 4], comps: usize, value: [f32; 4], limits: [Limits; 4]) -> Option<[f32; 4]> {
    let mut v = value;
    let mut changed = false;
    let color = comps >= 3 && channels[..3].iter().map(|c| c.letter).eq([Some('R'), Some('G'), Some('B')]);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let h = ui.spacing().interact_size.y;
        if color {
            let with_alpha = comps > 3 && channels[3].letter == Some('A');
            let mut c = egui::Rgba::from_rgba_unmultiplied(v[0].clamp(0.0, 1.0), v[1].clamp(0.0, 1.0), v[2].clamp(0.0, 1.0), if with_alpha { v[3].clamp(0.0, 1.0) } else { 1.0 });
            let alpha = if with_alpha { egui::color_picker::Alpha::OnlyBlend } else { egui::color_picker::Alpha::Opaque };
            let picked = ui
                .allocate_ui_with_layout(egui::vec2(SWATCH_W, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().interact_size.x = SWATCH_W;
                    egui::color_picker::color_edit_button_rgba(ui, &mut c, alpha).on_hover_text("Farbe wählen").changed()
                })
                .inner;
            if picked {
                v[0] = c.r();
                v[1] = c.g();
                v[2] = c.b();
                if with_alpha {
                    v[3] = c.a();
                }
                changed = true;
            }
        } else {
            ui.allocate_exact_size(egui::vec2(SWATCH_W, h), egui::Sense::hover());
        }
        for (i, c) in v.iter_mut().take(comps).enumerate() {
            ui.add_space(4.0);
            let ch = &channels[i];
            let (slot, _) = ui.allocate_exact_size(egui::vec2(CHANNEL_W, h), egui::Sense::hover());
            if let Some(l) = ch.letter {
                ui.painter().text(slot.center(), egui::Align2::CENTER_CENTER, l, egui::FontId::monospace(ui.style().text_styles[&egui::TextStyle::Body].size), channel_color(l));
            }
            let (lo, hi) = limits[i];
            let field = egui::DragValue::new(c).speed(0.01).max_decimals(4).range(lo..=hi).clamp_existing_to_range(false);
            let mut r = ui.add_sized([FIELD_W, h], field);
            if limits[i] != UNBOUNDED {
                r = r.on_hover_text(format!("Bereich: {lo} … {hi}"));
            }
            if let Some(l) = ch.letter {
                ui.painter().hline(r.rect.x_range().shrink(2.0), r.rect.bottom() - 1.0, egui::Stroke::new(2.0, channel_color(l)));
            }
            if let Some(help) = &ch.help {
                r = r.on_hover_text(help);
            }
            changed |= r.changed();
        }
    });
    if changed { edited_components(value, v, limits) } else { None }
}

/// Tooltip eines Parameters (Beschreibung, Typ, Gruppe, Default, Bereich).
fn param_hover(xml: &ShaderXml, p: &ResolvedParameter) -> String {
    let x = xml.parameter(&p.name);
    let mut hover = format!("{} · Gruppe {}\nDefault: {}", p.kind.name(), p.group, p.default_value.as_deref().unwrap_or("–"));
    if let Some(x) = x {
        if let (Some(lo), Some(hi)) = (&x.min_value, &x.max_value) {
            hover.push_str(&format!("\nBereich: {lo} … {hi}"));
        }
        if x.per_shape_instance {
            hover.push_str("\npro Shape-Instanz überschreibbar");
        }
    }
    match &p.description {
        Some(d) => format!("{}\n\n{hover}", d.replace("\\n", "\n")),
        None => hover,
    }
}

/// Abschnitt „Shader“ wie im GE-Material-Editor: Shader (Auswahl im Shader-Ordner des Basisspiels), Variation,
/// Shape Instance Material Parameters (`perShapeInstance`, je Shape), Material Parameters (`<CustomParameter>`) und
/// Textures (`<Custommap>` bzw. Default-Datei der Shader-XML).
#[allow(clippy::too_many_arguments)]
fn shader_ui(
    ui: &mut egui::Ui,
    st: &mut MaterialState,
    map: &mut MapDocument,
    shape: Option<NodeId>,
    material_index: u32,
    m: &Material,
    textures: Option<&TextureManager>,
    theme: &Theme,
) {
    let weak = theme.text_weak.c();
    let node = m.node;
    let ms = {
        let file = |fid: u32| map.file(fid).map(|f| (f.filename.clone(), f.path.clone()));
        st.shaders.material_shader(m, &file)
    };
    egui::CollapsingHeader::new(RichText::new("Shader").strong()).id_salt(("shader", node)).default_open(true).show(ui, |ui| {
        let row_w = (ui.available_width() - 130.0).max(120.0);
        egui::Grid::new(("shader-grid", node)).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Shader");
            ui.horizontal(|ui| {
                let (text, hover) = match (&ms, m.custom_shader_file) {
                    (Some(ms), _) => (RichText::new(&ms.filename).monospace(), ms.path.display().to_string()),
                    (None, Some(fid)) => (RichText::new(format!("Datei fehlt (fileId {fid})")).color(theme.error.c()), String::new()),
                    (None, None) => (RichText::new("Kein Shader (Standard)").color(weak), String::new()),
                };
                let pick = ui
                    .button(RichText::new(icons::FOLDER_OPEN).size(theme.font_size + 2.0))
                    .on_hover_text(if m.custom_shader_file.is_some() { "Anderen Shader wählen (Shader-Ordner des Basisspiels)" } else { "Shader wählen (Shader-Ordner des Basisspiels)" });
                let label = ui.add(egui::Label::new(text).truncate());
                if !hover.is_empty() {
                    label.on_hover_text(hover);
                }
                if pick.clicked() {
                    if let Some(p) = pick_shader(map, ms.as_ref().map(|s| s.path.as_path())) {
                        let xml = st.shaders.get(&p);
                        let filename = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                        if ms.as_ref().is_none_or(|s| s.filename != filename) {
                            edit_now(st, map, m, "Shader ändern", change_shader_commands(m, filename, xml.as_deref()));
                        }
                    }
                }
                if m.custom_shader_file.is_some() && ui.small_button(icons::X).on_hover_text("Shader entfernen (mit Variation, Parametern und Texturen)").clicked() {
                    edit_now(st, map, m, "Shader entfernen", remove_shader_commands(m));
                }
            });
            ui.end_row();
            let Some(ms) = &ms else { return };
            let Some(xml) = &ms.xml else {
                ui.label("");
                ui.label(RichText::new("Shader-XML nicht lesbar (siehe Log)").color(theme.error.c()));
                ui.end_row();
                return;
            };
            ui.label("Variation");
            let cur = m.custom_shader_variation.clone();
            let known = cur.as_deref().is_none_or(|v| xml.variation(v).is_some());
            let text = RichText::new(cur.clone().unwrap_or_else(|| "(keine)".into()));
            let text = if known { text } else { text.color(theme.error.c()) };
            let combo = egui::ComboBox::from_id_salt(("shader-variation", node)).selected_text(text).width(row_w.min(320.0)).show_ui(ui, |ui| {
                let mut pick = None;
                if ui.selectable_label(cur.is_none(), "(keine)").clicked() && cur.is_some() {
                    pick = Some(None);
                }
                for v in &xml.variations {
                    let r = ui.selectable_label(cur.as_deref() == Some(v.name.as_str()), &v.name);
                    let r = match &v.description {
                        Some(d) => r.on_hover_text(format!("{}\nGruppen: {}", d.replace("\\n", "\n"), v.groups.join(" "))),
                        None => r.on_hover_text(format!("Gruppen: {}", v.groups.join(" "))),
                    };
                    if r.clicked() && cur.as_deref() != Some(v.name.as_str()) {
                        pick = Some(Some(v.name.clone()));
                    }
                }
                pick
            });
            if !known {
                combo.response.on_hover_text("Variante fehlt in der Shader-XML");
            }
            if let Some(Some(pick)) = combo.inner {
                edit_now(st, map, m, "Variation", [Command::SetAttribute { node, name: "customShaderVariation".into(), value: pick }]);
            }
            ui.end_row();
            ui.label(RichText::new("Darstellung").color(weak));
            shader_status(ui, theme, ms, &st.shaders.status(ms, &|s| map.resolve_path(s)));
            ui.end_row();
            if let Some(r) = &ms.resolved {
                ui.label(RichText::new("Defines").color(weak));
                let defs = if r.config_defines.is_empty() { "–".to_string() } else { r.config_defines.join(" ") };
                ui.add(egui::Label::new(RichText::new(defs).monospace().small().color(weak)).wrap());
                ui.end_row();
            }
        });
        let Some(ms) = &ms else { return };
        let (Some(r), Some(xml)) = (&ms.resolved, ms.xml.as_ref()) else { return };
        let per_instance = |p: &ResolvedParameter| xml.parameter(&p.name).is_some_and(|x| x.per_shape_instance && x.array_size.is_none());

        // ---- Shape Instance Material Parameters
        let inst: Vec<&ResolvedParameter> = r.parameters.iter().filter(|p| per_instance(p)).collect();
        section_title(ui, theme, "Shape Instance Material Parameters", Some(inst.len()));
        if inst.is_empty() {
            ui.label(RichText::new("Der Shader hat in dieser Variation keine Parameter pro Shape-Instanz.").color(weak).small());
        } else if shape.is_none() {
            ui.label(RichText::new("Diese Werte gehören zu einem Objekt. Wähle eines mit diesem Material aus.").color(weak).small());
        } else if let Some(shape) = shape {
            let overrides = map.instance_parameters(shape);
            egui::Grid::new(("shader-instance-params", node, shape)).num_columns(3).spacing([14.0, 7.0]).min_col_width(130.0).striped(true).show(ui, |ui| {
                for p in inst {
                    let own = overrides.iter().find(|o| o.material_index == material_index && o.name == p.name);
                    let name = RichText::new(&p.name).monospace();
                    let name = if own.is_some() { name.strong() } else { name.color(weak) };
                    ui.label(name).on_hover_text(format!("{}\n\nOhne Instanzwert gilt der Material-Parameter.", param_hover(xml, p)));
                    let comps = p.kind.components().clamp(1, 4);
                    let value = match own {
                        Some(o) => {
                            let mut v = parse_floats(&o.value);
                            v.resize(4, 0.0);
                            [v[0], v[1], v[2], v[3]]
                        }
                        None => p.value,
                    };
                    if let Some(v) = components_edit(ui, &parameter_channels(&p.name, p.description.as_deref(), comps), comps, value, parameter_limits(xml, p)) {
                        edit_in_transaction(
                            map,
                            &format!("Instanz-Parameter {}", p.name),
                            Command::SetInstanceParameter { shape, material_index, name: p.name.clone(), value: Some(fmt_instance_value(&v[..comps])) },
                        );
                    }
                    if own.is_some() {
                        if ui.small_button(icons::ARROW_COUNTER_CLOCKWISE).on_hover_text("Instanzwert entfernen (Material-Parameter gilt)").clicked() {
                            run(map.execute(Command::SetInstanceParameter { shape, material_index, name: p.name.clone(), value: None }));
                        }
                    } else {
                        ui.label(RichText::new("Material").small().color(weak));
                    }
                    ui.end_row();
                }
            });
        }

        // ---- Material Parameters
        section_title(ui, theme, "Material Parameters", Some(r.parameters.len()));
        egui::Grid::new(("shader-material-params", node)).num_columns(3).spacing([14.0, 7.0]).min_col_width(130.0).striped(true).show(ui, |ui| {
            for p in &r.parameters {
                let overridden = p.override_value.is_some();
                let name = RichText::new(&p.name).monospace();
                let name = if overridden { name.strong() } else { name.color(weak) };
                ui.label(name).on_hover_text(param_hover(xml, p));
                let array = xml.parameter(&p.name).and_then(|x| x.array_size);
                if let Some(n) = array {
                    ui.label(RichText::new(format!("Array [{n}] (nur Anzeige)")).color(weak));
                } else {
                    let comps = p.kind.components().clamp(1, 4);
                    if let Some(v) = components_edit(ui, &parameter_channels(&p.name, p.description.as_deref(), comps), comps, p.value, parameter_limits(xml, p)) {
                        let value = fmt_shader_values(&v[..comps]);
                        edit_drag(st, map, m, &format!("Shader-Parameter {}", p.name), Command::SetCustomParameter { material: node, name: p.name.clone(), value: Some(value) });
                    }
                }
                if overridden {
                    if ui.small_button(icons::ARROW_COUNTER_CLOCKWISE).on_hover_text("Auf Default der Shader-XML zurücksetzen").clicked() {
                        edit_now(st, map, m, "Shader-Parameter zurücksetzen", [Command::SetCustomParameter { material: node, name: p.name.clone(), value: None }]);
                    }
                } else {
                    ui.label(RichText::new("Default").small().color(weak));
                }
                ui.end_row();
            }
        });
        if !r.unknown_parameters.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Ohne Entsprechung in Shader/Variation: {}", r.unknown_parameters.join(", "))).color(theme.warn.c()).small());
                if ui.small_button("Entfernen").on_hover_text("Diese <CustomParameter> aus dem Material löschen").clicked() {
                    let cmds = r.unknown_parameters.iter().map(|n| Command::SetCustomParameter { material: node, name: n.clone(), value: None });
                    edit_now(st, map, m, "Verwaiste Parameter entfernen", cmds);
                }
            });
        }

        // ---- Textures
        section_title(ui, theme, "Textures", Some(r.maps.len()));
        egui::Grid::new(("shader-textures", node)).num_columns(2).spacing([8.0, 4.0]).striped(true).show(ui, |ui| {
            for cm in &r.maps {
                ui.label(RichText::new(&cm.name).monospace()).on_hover_text(format!("Gruppe {}{}", cm.group, if cm.srgb { ", sRGB" } else { ", linear" }));
                let (text, path) = match (cm.file_id.and_then(|f| map.file(f)), &cm.default_filename) {
                    (Some(f), _) => (RichText::new(shorten_path(&f.filename, PATH_CHARS)).monospace(), Some(f.path.clone())),
                    (None, _) if cm.file_id.is_some() => (RichText::new("Dateiverweis fehlt").color(theme.error.c()), None),
                    (None, Some(d)) => (RichText::new(format!("(Standard) {}", shorten_path(d, PATH_CHARS))).monospace().color(weak), Some(map.resolve_path(d))),
                    (None, None) => (RichText::new("–").color(weak), None),
                };
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(icons::FOLDER_OPEN).size(theme.font_size + 2.0)).on_hover_text("Textur wählen").clicked() {
                        let own = path.as_deref().filter(|_| cm.file_id.is_some());
                        if let Some(p) = pick_texture(st, map, own, path.as_deref()) {
                            let filename = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                            edit_now(st, map, m, "Textur zuweisen", [Command::SetCustomMap { material: node, name: cm.name.clone(), filename: Some(filename) }]);
                        }
                    }
                    let size = path.as_ref().and_then(|p| match textures.and_then(|t| t.get(p, cm.srgb)) {
                        Some(TexState::Loaded { info, .. }) => Some(format!("{}×{} {:?}", info.native.map_or(info.width, |n| n.0), info.native.map_or(info.height, |n| n.1), info.format)),
                        _ => None,
                    });
                    let r = ui.add(egui::Label::new(text).truncate());
                    if let Some(p) = &path {
                        r.on_hover_text(match &size {
                            Some(s) => format!("{}\n{s}", p.display()),
                            None => p.display().to_string(),
                        });
                    }
                    if cm.file_id.is_some() && ui.small_button(icons::ARROW_COUNTER_CLOCKWISE).on_hover_text("Auf Standardtextur des Shaders zurücksetzen").clicked() {
                        edit_now(st, map, m, "Textur zurücksetzen", [Command::SetCustomMap { material: node, name: cm.name.clone(), filename: None }]);
                    }
                });
                ui.end_row();
            }
        });
        if !r.unknown_maps.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Custommap ohne Entsprechung: {}", r.unknown_maps.join(", "))).color(theme.warn.c()).small());
                if ui.small_button("Entfernen").on_hover_text("Diese <Custommap> aus dem Material löschen").clicked() {
                    let cmds = r.unknown_maps.iter().map(|n| Command::SetCustomMap { material: node, name: n.clone(), filename: None });
                    edit_now(st, map, m, "Verwaiste Texturen entfernen", cmds);
                }
            });
        }
    });
}

/// Längste angezeigte Pfadlänge (Zeichen); längere Pfade werden vorne gekürzt, der Dateiname bleibt sichtbar.
const PATH_CHARS: usize = 44;

/// `$data/…/sehr/langer/pfad/datei.dds` → `…/pfad/datei.dds` (ganze Ordnernamen, mind. der Dateiname).
pub fn shorten_path(path: &str, max: usize) -> String {
    if path.chars().count() <= max {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let mut tail = parts.last().copied().unwrap_or_default().to_string();
    for p in parts.iter().rev().skip(1) {
        let next = format!("{p}/{tail}");
        if next.chars().count() + 2 > max {
            break;
        }
        tail = next;
    }
    format!("…/{tail}")
}

/// Shader-XML wählen; startet im Shader-Ordner des Basisspiels (`$data/shaders`).
fn pick_shader(map: &MapDocument, current: Option<&Path>) -> Option<PathBuf> {
    let mut d = crate::file_dialog::FileDialog::new().add_filter("Shader", &["xml"]).set_title("Shader wählen");
    let shaders = map.path_config().data_dir.join("shaders");
    let dir = Some(shaders).filter(|p| p.is_dir()).or_else(|| current.and_then(Path::parent).filter(|p| p.is_dir()).map(Path::to_path_buf));
    if let Some(dir) = dir {
        d = crate::file_dialog::with_dir(d, &dir);
    }
    d.pick_file()
}

/// Farbwähler (Popup) für `v`; `true` bei Änderung.
fn color_from_picker(ui: &mut egui::Ui, node: NodeId, v: &mut [f32; 4]) -> bool {
    let mut c = egui::Rgba::from_rgba_unmultiplied(v[0], v[1], v[2], v[3]);
    let r = ui.push_id(("diffuse-picker", node), |ui| egui::color_picker::color_edit_button_rgba(ui, &mut c, egui::color_picker::Alpha::OnlyBlend)).inner;
    if r.changed() {
        *v = [c.r(), c.g(), c.b(), c.a()];
        return true;
    }
    false
}

/// Lenkt Material-Befehle auf die Kopie um (Material und Kinder in gleicher Reihenfolge).
fn remap(c: &mut Command, nodes: &HashMap<NodeId, NodeId>) {
    let n = match c {
        Command::SetAttribute { node, .. } => node,
        Command::SetMaterialTexture { material, .. }
        | Command::SetCustomMap { material, .. }
        | Command::SetCustomParameter { material, .. }
        | Command::SetCustomShader { material, .. } => material,
        _ => return,
    };
    if let Some(&x) = nodes.get(n) {
        *n = x;
    }
}

/// Material-Änderung wie im GE: ohne geteilten Editor gilt sie nur für das ausgewählte Objekt – benutzen andere
/// Objekte dasselbe Material, bekommt es vorher eine eigene Kopie (im selben Undo-Schritt) und die Befehle gehen
/// an die Kopie. Mit geteiltem Editor wird das Material selbst geändert. Danach wird auf gleiche Materialien geprüft.
fn apply_material_edit(st: &mut MaterialState, map: &mut MapDocument, m: &Material, label: &str, mut cmds: Vec<Command>, keep_open: bool) {
    if cmds.is_empty() {
        return;
    }
    let opened = map.transaction_len().is_none();
    map.begin_transaction(label);
    if let (false, Some(owner)) = (st.shared, st.target) {
        match map.isolate_material(owner, m.material_id) {
            Ok(id) if id != m.material_id => {
                if let Some(copy) = map.material(id).map(|c| c.node) {
                    let doc = map.document();
                    let nodes: HashMap<NodeId, NodeId> = doc.descendants(m.node).zip(doc.descendants(copy)).collect();
                    for c in &mut cmds {
                        remap(c, &nodes);
                    }
                    tracing::info!("Material „{}“ für {} kopiert (materialId {id}); andere Objekte behalten materialId {}", m.name, map.name(owner), m.material_id);
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("Material nicht objektbezogen bearbeitbar, ändere das ganze Material: {e}"),
        }
    }
    for c in cmds {
        if let Err(e) = map.execute(c) {
            tracing::error!("{e}");
            if opened {
                map.cancel_transaction();
            }
            return;
        }
    }
    if opened && !keep_open {
        map.commit_transaction();
    }
    st.merge_pending = true;
}

fn edit_now(st: &mut MaterialState, map: &mut MapDocument, m: &Material, label: &str, cmds: impl IntoIterator<Item = Command>) {
    apply_material_edit(st, map, m, label, cmds.into_iter().collect(), false);
}

/// Kontinuierliche Material-Änderung (Slider, Drag, Picker): ein Undo-Schritt bis zum Loslassen der Maus.
fn edit_drag(st: &mut MaterialState, map: &mut MapDocument, m: &Material, label: &str, cmd: Command) {
    apply_material_edit(st, map, m, label, vec![cmd], true);
}

/// Kontinuierliche Änderungen (Slider, Drag, Picker) als ein Undo-Schritt: Transaktion bleibt offen, bis
/// keine Maustaste mehr gedrückt ist (die App schließt sie dann).
fn edit_in_transaction(map: &mut MapDocument, label: &str, cmd: Command) {
    map.begin_transaction(label);
    run(map.execute(cmd));
}

#[allow(clippy::too_many_arguments)]
fn texture_slot(
    ui: &mut egui::Ui,
    st: &mut MaterialState,
    map: &mut MapDocument,
    m: &Material,
    slot: &str,
    srgb: bool,
    textures: Option<&TextureManager>,
    theme: &Theme,
) {
    let weak = theme.text_weak.c();
    let file = m.slot_file(slot).and_then(|f| map.file(f).cloned());
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            // Vorschau
            let state = file.as_ref().and_then(|f| textures.and_then(|t| t.get(&f.path, srgb)));
            let size = egui::vec2(40.0, 40.0);
            match state {
                Some(TexState::Loaded { info, .. }) if info.thumbnail.is_some() => {
                    let key = (file.as_ref().map(|f| f.path.clone()).unwrap_or_default(), srgb);
                    let tex = st.thumbs.entry(key).or_insert_with(|| {
                        let (w, h, px) = info.thumbnail.clone().expect("thumbnail");
                        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                        ui.ctx().load_texture(format!("thumb-{}", info.resolved.display()), img, egui::TextureOptions::LINEAR)
                    });
                    ui.add(egui::Image::new((tex.id(), size)));
                }
                _ => {
                    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect_stroke(r, 2.0, egui::Stroke::new(1.0, weak), egui::StrokeKind::Inside);
                }
            }
            ui.vertical(|ui| {
                match &file {
                    Some(f) => {
                        ui.add(egui::Label::new(RichText::new(&f.filename).monospace()).truncate()).on_hover_text(f.path.display().to_string());
                    }
                    None => {
                        ui.label(RichText::new("–").color(weak));
                    }
                }
                ui.horizontal(|ui| {
                    if ui.small_button(format!("{} Datei…", icons::FOLDER_OPEN)).clicked() {
                        if let Some(p) = pick_texture(st, map, file.as_ref().map(|f| f.path.as_path()), None) {
                            let name = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                            let label = format!("{} zuweisen", SLOTS.iter().find(|s| s.0 == slot).map_or(slot, |s| s.1));
                            edit_now(st, map, m, &label, texture_commands(m, slot, Some(name)));
                        }
                    }
                    if file.is_some() && ui.small_button(icons::X).on_hover_text("Textur entfernen").clicked() {
                        let label = format!("{} entfernen", SLOTS.iter().find(|s| s.0 == slot).map_or(slot, |s| s.1));
                        edit_now(st, map, m, &label, texture_commands(m, slot, None));
                    }
                    if let Some(s) = state {
                        let text = match s {
                            TexState::Pending => "lädt…".to_string(),
                            TexState::Loaded { info, .. } => format!(
                                "{}×{} {:?}, {} Mips{}{}{}",
                                info.native.map_or(info.width, |n| n.0),
                                info.native.map_or(info.height, |n| n.1),
                                info.format,
                                info.native.map_or(info.mips, |n| n.2),
                                if info.native.is_some_and(|n| n.0 != info.width) { format!(" (geladen {}×{})", info.width, info.height) } else { String::new() },
                                if info.alpha_used { ", Alpha" } else { "" },
                                if info.cpu_decoded { ", CPU" } else { "" }
                            ),
                            TexState::Missing(_) => "fehlt".to_string(),
                            TexState::Failed(e) => format!("Fehler: {e}"),
                        };
                        let color = if matches!(s, TexState::Missing(_) | TexState::Failed(_)) { theme.error.c() } else { weak };
                        let r = ui.label(RichText::new(text).color(color).small());
                        if let TexState::Loaded { info, .. } = s {
                            r.on_hover_text(info.resolved.display().to_string());
                        }
                    }
                });
            });
        });
    });
}

/// Startordner des Texturdialogs: Ordner der zugewiesenen Datei, sonst der zuletzt gewählte (Gloss Map landet bei der
/// eben gewählten Diffuse Map), sonst die Standarddatei des Shaders, sonst die I3D.
fn texture_start_dir(current: Option<&Path>, last: Option<&Path>, fallback: Option<&Path>, i3d: Option<&Path>) -> Option<PathBuf> {
    let parent = |p: Option<&Path>| p.and_then(Path::parent).filter(|d| d.is_dir()).map(Path::to_path_buf);
    parent(current).or_else(|| last.filter(|d| d.is_dir()).map(Path::to_path_buf)).or_else(|| parent(fallback)).or_else(|| parent(i3d))
}

/// `current`: zugewiesene Datei, `fallback`: Standarddatei des Shaders.
fn pick_texture(st: &mut MaterialState, map: &MapDocument, current: Option<&Path>, fallback: Option<&Path>) -> Option<PathBuf> {
    let mut d = crate::file_dialog::FileDialog::new().add_filter("Textur", &["dds", "png"]).set_title("Textur wählen");
    if let Some(dir) = texture_start_dir(current, st.texture_dir.as_deref(), fallback, map.path()) {
        d = crate::file_dialog::with_dir(d, &dir);
    }
    let picked = d.pick_file()?;
    st.texture_dir = picked.parent().map(Path::to_path_buf);
    Some(picked)
}

/// Abfrage wie im GE, wenn ein Material nach einer Änderung dieselben Eigenschaften wie ein anderes hat (Name egal).
fn merge_dialog(ctx: &egui::Context, st: &mut MaterialState, map: &mut MapDocument) {
    let Some((from, into)) = st.merge_prompt else { return };
    let (Some(a), Some(b)) = (map.material(from).map(|m| m.name.clone()), map.material(into).map(|m| m.name.clone())) else {
        st.merge_prompt = None;
        return;
    };
    let mut choice = None;
    egui::Modal::new(egui::Id::new("material-merge")).show(ctx, |ui| {
        ui.heading("Materialien zusammenfassen?");
        ui.add_space(4.0);
        ui.label(format!("„{a}“ (materialId {from}) hat jetzt dieselben Eigenschaften wie „{b}“ (materialId {into})."));
        ui.label(RichText::new(format!("Beim Zusammenfassen verweisen alle Objekte auf „{b}“, materialId {from} wird gelöscht.")).small());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(format!("{} Zusammenfassen", icons::CHECK)).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                choice = Some(true);
            }
            if ui.button("Getrennt lassen").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                choice = Some(false);
            }
        });
    });
    match choice {
        Some(true) => {
            st.merge_prompt = None;
            match map.merge_material(from, into) {
                Ok(n) => tracing::info!(success = true, "Material „{a}“ (materialId {from}) mit „{b}“ (materialId {into}) zusammengefasst, {n} Verweise umgestellt"),
                Err(e) => tracing::error!("Zusammenfassen fehlgeschlagen: {e}"),
            }
        }
        Some(false) => st.merge_prompt = None,
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_limits_follow_xml_per_component() {
        let hsl = |i| component_limits(Some("-1 0 0"), Some("1 4 8"), Some("0 1 1"), i);
        assert_eq!([hsl(0), hsl(1), hsl(2)], [(-1., 1.), (0., 4.), (0., 8.)]);
        assert_eq!(component_limits(Some("0.001"), Some("1"), None, 0), (0.001, 1.));
        assert_eq!(component_limits(Some("-10"), None, Some("0"), 2), (-10., f32::INFINITY));
        assert_eq!(component_limits(None, Some("2"), Some("0"), 0), (f32::NEG_INFINITY, 2.));
        assert_eq!(component_limits(Some("2"), Some("1"), None, 0), UNBOUNDED);
        assert_eq!(component_limits(Some("0 bad -2"), Some("1"), None, 2), (-2., 1.));
    }

    #[test]
    fn shader_limits_only_infer_normalized_defaults() {
        let infer = |i| component_limits(None, None, Some("0 1 -1 1.5"), i);
        assert_eq!([infer(0), infer(1), infer(2), infer(3)], [(0., 1.), (0., 1.), UNBOUNDED, UNBOUNDED]);
        assert_eq!(component_limits(None, None, None, 0), UNBOUNDED);
    }

    #[test]
    fn shader_limits_preserve_unedited_outliers() {
        let original = [1.2345678, -2., 0.5, 0.];
        let limits = [(0., 1.); 4];
        assert_eq!(edited_components(original, original, limits), None);
        let edited = edited_components(original, [original[0], -2., 5., -4.], limits).unwrap();
        assert_eq!(edited, [original[0], -2., 1., 0.]);
        assert_eq!(parse_floats(&fmt_instance_value(&edited)), edited);
        assert_eq!(parse_floats(&fmt_shader_values(&edited)), edited);
    }
    use crate::render_sync::tests::doc;

    const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="tex/a_diffuse.png"/>
  </Files>
  <Materials>
    <Material name="col" materialId="1" diffuseColor="1 0 0 1" specularColor="0.8 1 0.5">
    </Material>
    <Material name="tex" materialId="2">
      <Texture fileId="1"/>
    </Material>
  </Materials>
  <Scene/>
</i3D>"#;

    #[test]
    fn texture_assignment_keeps_ge_exclusivity_and_undoes_exactly() {
        let mut map = doc(XML);
        let original = map.document().write();
        let col = map.material(1).unwrap().clone();
        run(map.execute_all("Diffuse Map zuweisen", texture_commands(&col, "Texture", Some("tex/b_diffuse.png".into()))));
        let m = map.material(1).unwrap();
        assert_eq!(m.diffuse_color, None, "diffuseColor nur ohne Diffuse Map");
        assert_eq!(map.file(m.diffuse_file.unwrap()).unwrap().filename, "tex/b_diffuse.png");
        let m = m.clone();
        run(map.execute_all("Gloss Map zuweisen", texture_commands(&m, "Glossmap", Some("tex/a_diffuse.png".into()))));
        assert_eq!(map.material(1).unwrap().specular_color, None, "specularColor nur ohne Gloss Map");
        let tex = map.material(2).unwrap().clone();
        run(map.execute_all("Diffuse Map entfernen", texture_commands(&tex, "Texture", None)));
        assert_eq!(map.material(2).unwrap().diffuse_color, Some([0.5, 0.5, 0.5, 1.0]));
        assert_eq!(map.undo_label(), Some("Diffuse Map entfernen"));
        while map.undo() {}
        assert_eq!(map.document().write(), original, "Undo byte-identisch");
    }

    #[test]
    fn empty_texture_slots_start_in_the_last_chosen_folder() {
        let base = std::env::temp_dir().join(format!("betterge-texdir-{}", std::process::id()));
        let dir = |n: &str| {
            let d = base.join(n);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let (own, last, shader, map) = (dir("own"), dir("last"), dir("shader"), dir("map"));
        let (own_file, shader_file, i3d) = (own.join("a.png"), shader.join("d.png"), map.join("m.i3d"));
        let start = |c: Option<&Path>, l: Option<&Path>| texture_start_dir(c, l, Some(&shader_file), Some(&i3d));
        assert_eq!(start(Some(&own_file), Some(&last)), Some(own.clone()), "zugewiesene Datei geht vor");
        assert_eq!(start(None, Some(&last)), Some(last.clone()), "leerer Platz: zuletzt gewählter Ordner");
        assert_eq!(start(None, None), Some(shader));
        assert_eq!(texture_start_dir(None, None, None, Some(&i3d)), Some(map));
        assert_eq!(start(Some(&base.join("weg/a.png")), Some(&last)), Some(last), "Ordner der Datei fehlt");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn opening_from_the_list_prefers_the_selected_object() {
        let mut map = doc(SHARED);
        let a = map.find_by_name("a").unwrap();
        let mut st = MaterialState::default();
        st.open(&map, 2);
        assert_eq!(st.pinned, Some(2));
        map.selection.set([a]);
        st.open(&map, 2);
        assert_eq!(st.pinned, Some(2), "gehört nicht zum Objekt");
        st.index.refresh(&map);
        st.select_users(&mut map, 1);
        assert_eq!((map.selection.len(), st.want), (2, Some(1)));
        // Einstellungen überleben das Laden einer anderen Map, das geöffnete Material nicht
        st.texture_dir = Some("D:/tex".into());
        st.reset();
        assert_eq!((st.pinned, st.texture_dir.as_deref()), (None, Some(Path::new("D:/tex"))));
    }

    #[test]
    fn color_parameters_are_labelled_rgba() {
        assert!(is_color_param("colorScale", 3) && is_color_param("emitColor", 4) && is_color_param("placeableColorScale", 4));
        assert!(!is_color_param("colorMat0", 1), "einzelne Werte sind keine Farbe");
        assert!(!is_color_param("hideArea", 4));
        let letters = |c: [Channel; 4]| c.map(|c| c.letter);
        assert_eq!(letters(parameter_channels("colorScale", None, 4)), [Some('R'), Some('G'), Some('B'), Some('A')]);
        assert_eq!(letters(parameter_channels("hideArea", None, 4)), [None; 4], "ohne Angabe keine Buchstaben");
        // Der Shader legt die Kanäle über seine Beschreibung fest (placeableShader.xml)
        let c = parameter_channels("harvestPosition", Some("XYZ - current harvest world postion // shaking center point\\nW   - harvest intensity"), 4);
        assert_eq!(letters(c.clone()), [Some('X'), Some('Y'), Some('Z'), Some('W')]);
        assert_eq!(c[3].help.as_deref(), Some("W – harvest intensity"));
        let c = parameter_channels("shakeScale", Some("XY - max xz offset\\nZ - max intensity\\nW  - max distance"), 4);
        assert_eq!(letters(c), [Some('X'), Some('Y'), Some('Z'), Some('W')]);
        let c = parameter_channels("hideByIndex", Some("hide sub-mesh with index > X\\nY - amount of indexes"), 2);
        assert_eq!(letters(c), [None, Some('Y'), None, None]);
        // Beschreibung schlägt den Namen: placeableColorScale ist XYZ + W
        let c = parameter_channels("placeableColorScale", Some("XYZ - color\\nW>0 - blend XYZ to diffuseColor"), 4);
        assert_eq!(letters(c), [Some('X'), Some('Y'), Some('Z'), None]);
        let c = parameter_channels("tint", Some("RGB - tint color"), 3);
        assert_eq!(letters(c), [Some('R'), Some('G'), Some('B'), None]);
        // Einzelwerte ohne Buchstaben, die Erklärung bleibt
        let c = parameter_channels("yOffset", Some("X - offset vertices"), 1);
        assert_eq!(c[0], Channel { letter: None, help: Some("X – offset vertices".into()) });
        // ungültige Angaben werden ignoriert
        assert_eq!(letters(parameter_channels("p", Some("YX - falsch\\nZ - zu groß"), 2)), [None; 4]);
    }

    #[test]
    fn long_texture_paths_are_shortened_from_the_front() {
        assert_eq!(shorten_path("tex/a.dds", 44), "tex/a.dds");
        let p = "$data/vehicles/someBrand/someVehicle/textures/detail/shared_diffuse.dds";
        let s = shorten_path(p, 44);
        assert!(s.starts_with("…/") && s.ends_with("/detail/shared_diffuse.dds") && s.chars().count() <= 44, "{s}");
        assert_eq!(shorten_path("$data/x/a_very_long_file_name_that_does_not_fit.dds", 20), "…/a_very_long_file_name_that_does_not_fit.dds");
    }

    #[test]
    fn float_formatting() {
        assert_eq!(fmt_floats(&[0.5, 1.0, 0.25]), "0.5 1 0.25");
        // GE: jede Komponente gefolgt von einem Leerzeichen (mapUS: yOffset="-0.00832367 ")
        assert_eq!(fmt_instance_value(&[-0.00832367]), "-0.00832367 ");
        assert_eq!(fmt_instance_value(&[1.0, 0.0, 1.0, 1.0]), "1 0 1 1 ");
    }

    const SHADER: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<CustomShader version="5">
    <Parameters>
        <Parameter name="a" target="a" type="float" group="base" defaultValue="1"/>
    </Parameters>
    <Variations>
        <Variation name="keep" groups="base"/>
    </Variations>
</CustomShader>"#;

    const SHADED: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="$data/shaders/old.xml"/>
    <File fileId="2" filename="tex/m.png"/>
  </Files>
  <Materials>
    <Material name="s" materialId="1" customShaderId="1" customShaderVariation="gone">
      <CustomParameter name="a" value="2"/>
      <Custommap name="mMap" fileId="2"/>
    </Material>
  </Materials>
  <Scene/>
</i3D>"#;

    #[test]
    fn changing_and_removing_the_shader_is_one_undo_step() {
        let mut map = doc(SHADED);
        let original = map.document().write();
        let xml = ShaderXml::parse(SHADER).unwrap();
        let m = map.material(1).unwrap().clone();
        // unbekannte Variante fällt weg, Parameter/Maps bleiben
        run(map.execute_all("Shader ändern", change_shader_commands(&m, "$data/shaders/new.xml".into(), Some(&xml))));
        let n = map.material(1).unwrap().clone();
        assert_eq!(map.file(n.custom_shader_file.unwrap()).unwrap().filename, "$data/shaders/new.xml");
        assert_eq!(n.custom_shader_variation, None);
        assert_eq!(n.custom_parameters.len(), 1);
        assert_eq!(map.undo_label(), Some("Shader ändern"));
        // bekannte Variante bleibt
        run(map.execute(Command::SetAttribute { node: n.node, name: "customShaderVariation".into(), value: Some("keep".into()) }));
        let n = map.material(1).unwrap().clone();
        assert_eq!(change_shader_commands(&n, "x.xml".into(), Some(&xml)).len(), 1);
        // entfernen: Shader, Variante, Parameter und Maps
        run(map.execute_all("Shader entfernen", remove_shader_commands(&n)));
        let r = map.material(1).unwrap();
        assert!(r.custom_shader_file.is_none() && r.custom_shader_variation.is_none());
        assert!(r.custom_parameters.is_empty() && r.custom_maps.is_empty());
        while map.undo() {}
        assert_eq!(map.document().write(), original, "Undo byte-identisch");
    }

    const SHARED: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Materials>
    <Material name="red" materialId="1" diffuseColor="1 0 0 1"/>
    <Material name="green" materialId="2" diffuseColor="0 1 0 1"/>
  </Materials>
  <Scene>
    <Shape name="a" materialIds="1" nodeId="1"/>
    <Shape name="b" materialIds="1" nodeId="2"/>
  </Scene>
</i3D>"#;

    #[test]
    fn editing_without_shared_editor_copies_the_material_for_the_object() {
        let mut map = doc(SHARED);
        let original = map.document().write();
        let a = map.find_by_name("a").unwrap();
        let b = map.find_by_name("b").unwrap();
        let mut st = MaterialState { target: Some(a), ..Default::default() };
        let red = map.material(1).unwrap().clone();
        edit_now(&mut st, &mut map, &red, "Alpha Blending", [Command::SetAttribute { node: red.node, name: "alphaBlending".into(), value: Some("true".into()) }]);
        assert_eq!(map.attr(a, "materialIds").as_deref(), Some("3"));
        assert_eq!(map.attr(b, "materialIds").as_deref(), Some("1"));
        assert!(map.material(3).unwrap().alpha_blending);
        assert!(!map.material(1).unwrap().alpha_blending);
        assert!(st.merge_pending);
        assert_eq!(map.undo_label(), Some("Alpha Blending"));
        assert!(map.undo());
        assert!(!map.can_undo(), "Kopie und Änderung sind ein Schritt");
        assert_eq!(map.document().write(), original);

        // Drag: Kopie nur beim ersten Frame, danach wird die Kopie weiter geändert
        assert!(map.redo());
        let copy = map.material(3).unwrap().clone();
        edit_drag(&mut st, &mut map, &copy, "Diffuse Color", Command::SetAttribute { node: copy.node, name: "diffuseColor".into(), value: Some("0 1 0 1".into()) });
        map.commit_transaction();
        assert_eq!(map.materials().len(), 3);
        // jetzt wieder gleich: rot → nein, Kopie (Alpha) ≠ green
        assert_eq!(map.identical_material(3), None);
        let copy = map.material(3).unwrap().clone();
        edit_now(&mut st, &mut map, &copy, "Alpha Blending", [Command::SetAttribute { node: copy.node, name: "alphaBlending".into(), value: None }]);
        assert_eq!(map.identical_material(3), Some(2), "gleich wie green, Name egal");
    }

    #[test]
    fn shared_editor_changes_the_material_itself() {
        let mut map = doc(SHARED);
        let a = map.find_by_name("a").unwrap();
        let mut st = MaterialState { target: Some(a), shared: true, ..Default::default() };
        let red = map.material(1).unwrap().clone();
        edit_now(&mut st, &mut map, &red, "Alpha Blending", [Command::SetAttribute { node: red.node, name: "alphaBlending".into(), value: Some("true".into()) }]);
        assert_eq!(map.materials().len(), 2);
        assert_eq!(map.attr(a, "materialIds").as_deref(), Some("1"));
        assert!(map.material(1).unwrap().alpha_blending);
    }
}
