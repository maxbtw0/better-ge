//! Beläge des Road Toolkit: Auswahl mit Vorschau und Editor für eigene Texturen. Im Editor zieht man auf dem Bild,
//! wo Fahrbahn, Seitenstreifen und Mittelstreifen liegen. Eigene Beläge liegen in der Map und zusätzlich in einer
//! Bibliothek im Einstellungsordner, damit sie in der nächsten Map wieder da sind. Pflaster für Gehwege und Inseln
//! ([`Target::Paving`]) nutzen denselben Editor mit Bordstein statt Seitenstreifen.

use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, vec2, Color32, Rect, RichText, Stroke};
use egui_phosphor::regular as icons;
use scene::roads::{builtin_pavings, builtin_surfaces, surface_label, Network, Surface};
use scene::MapDocument;

use super::{number, LABEL};
use crate::dialog::{bar, dialog, Kind};
use crate::panels::widgets::{form_row, group, Rgba, Thumb, Thumbs, FOOTER_BUTTON};
use crate::theme::Theme;

const IMAGE: f32 = 300.0;
/// Farben der Bänder.
const COLORS: [Color32; 3] = [Color32::from_rgb(90, 160, 255), Color32::from_rgb(255, 190, 60), Color32::from_rgb(120, 220, 120)];

/// Wofür ein Belag gedacht ist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    Road,
    Paving,
}

impl Target {
    fn builtin(self) -> Vec<Surface> {
        if self == Self::Road { builtin_surfaces() } else { builtin_pavings() }
    }

    fn own(self, net: &Network) -> &Vec<Surface> {
        if self == Self::Road { &net.surfaces } else { &net.pavings }
    }

    fn own_mut(self, net: &mut Network) -> &mut Vec<Surface> {
        if self == Self::Road { &mut net.surfaces } else { &mut net.pavings }
    }

    fn noun(self) -> &'static str {
        if self == Self::Road { t!("Surface##road") } else { t!("Paving") }
    }

    fn bands(self) -> [&'static str; 3] {
        if self == Self::Road { [t!("Carriageway"), t!("Side strip"), t!("Center strip")] } else { [t!("Area"), t!("Curb"), ""] }
    }
}

struct Editor {
    surface: Surface,
    /// Gegriffener Rand: Band, Seite.
    grip: Option<(usize, usize)>,
    pos: Option<egui::Pos2>,
}

#[derive(Default)]
pub struct SurfaceState {
    target: Target,
    editor: Option<Editor>,
    small: Thumbs,
    large: Thumbs,
    dir: Option<PathBuf>,
    /// Bibliothek, beim ersten Öffnen der Liste geladen.
    library: Option<Vec<Surface>>,
}

fn load(p: &Path, size: u32) -> Option<Rgba> {
    let (w, h, mut px) = render::assets::load_rgba(p, size).ok()?;
    // Alpha blendet nur die Ränder, hier soll die Farbe zu sehen sein
    px.chunks_exact_mut(4).for_each(|c| c[3] = 255);
    Some((w, h, px))
}

fn library_file(target: Target) -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join(if target == Target::Road { "road_surfaces.json" } else { "road_pavings.json" }))
}

/// Dateinamen eines Belags umschreiben.
fn map_files(s: &Surface, f: impl Fn(&str) -> String) -> Surface {
    let one = |n: &String| if n.is_empty() || n.starts_with('$') { n.clone() } else { f(n) };
    Surface { diffuse: one(&s.diffuse), normal: one(&s.normal), specular: one(&s.specular), ..s.clone() }
}

/// Zugehörige Textur neben der Diffuse, z. B. `road_normal.dds`.
fn sibling(diffuse: &Path, kind: &str) -> Option<PathBuf> {
    let stem = diffuse.file_stem()?.to_str()?;
    let base = ["_diffuse", "_Diffuse", "_d"].iter().find_map(|s| stem.strip_suffix(s)).unwrap_or(stem);
    let ext = diffuse.extension()?.to_str()?;
    [ext, "dds", "png"].iter().map(|e| diffuse.with_file_name(format!("{base}_{kind}.{e}"))).find(|p| p.is_file())
}

/// Ausschnitt der Textur mit der Fahrbahn.
fn road_uv(s: &Surface) -> Rect {
    let [a, b] = [s.road[0].min(s.road[1]), s.road[0].max(s.road[1])];
    if s.horizontal { Rect::from_min_max(pos2(0.0, a), pos2(0.5, b)) } else { Rect::from_min_max(pos2(a, 0.0), pos2(b, 0.5)) }
}

impl SurfaceState {
    pub fn pavings() -> Self {
        Self { target: Target::Paving, ..Default::default() }
    }

    fn library(&mut self) -> &mut Vec<Surface> {
        let target = self.target;
        self.library.get_or_insert_with(|| {
            let text = library_file(target).and_then(|p| std::fs::read_to_string(p).ok());
            text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
        })
    }

    fn remember(&mut self, map: &MapDocument, s: &Surface) {
        let absolute = map_files(s, |n| map.resolve_path(n).to_string_lossy().replace('\\', "/"));
        let list = self.library();
        list.retain(|x| x.name != s.name);
        list.push(absolute);
        let text = serde_json::to_string_pretty(&*list).expect("reine Daten");
        let Some(p) = library_file(self.target) else { return };
        let written = p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&p, text));
        if let Err(e) = written {
            tracing::warn!("{}: {e}", p.display());
        }
    }

    /// Auswahlliste mit Knöpfen zum Anlegen und Bearbeiten. `true` = der Editor wurde geöffnet.
    pub fn row_ui(&mut self, ui: &mut egui::Ui, map: &MapDocument, net: &mut Network, name: &mut String, theme: &Theme) -> bool {
        let (button, gap) = (34.0, ui.spacing().item_spacing.x);
        let before = self.editor.is_some();
        // Eigener Rahmen: Lange Namen kürzen, statt die Knöpfe hinauszuschieben
        let width = (ui.available_width() - 2.0 * (button + gap)).max(40.0);
        ui.allocate_ui(vec2(width, ui.spacing().interact_size.y), |ui| {
            ui.set_max_width(width);
            self.pick(ui, map, net, name, width, theme);
        });
        let size = [button, ui.spacing().interact_size.y];
        let noun = self.target.noun();
        if ui.add_sized(size, egui::Button::new(icons::PLUS)).on_hover_text(t!("Create {noun} from your own texture.")).clicked() {
            self.create(net);
        }
        let own = self.target.own(net).iter().any(|s| s.name == *name);
        let hint = if own { t!("Edit {noun}: choose a texture and define where the individual strips are on it.") } else { t!("Edit a copy of this included {noun}.") };
        if ui.add_sized(size, egui::Button::new(icons::PENCIL_SIMPLE)).on_hover_text(hint).clicked() {
            let s = if self.target == Target::Road { net.surface(name) } else { net.paving(name) };
            self.open(&s, net);
        }
        self.editor.is_some() && !before
    }

    /// Auswahlliste. Ein Belag aus der Bibliothek kommt dabei in die Map.
    pub fn pick(&mut self, ui: &mut egui::Ui, map: &MapDocument, net: &mut Network, name: &mut String, width: f32, theme: &Theme) {
        egui::ComboBox::from_id_salt("surface").width(width).truncate().selected_text(surface_label(name)).height(360.0).show_ui(ui, |ui| {
            let target = self.target;
            let create = t!("{}  Create {}…", icons::PLUS, if target == Target::Road { t!("own surface") } else { t!("own paving") });
            if ui.selectable_label(false, create).clicked() {
                self.create(net);
                ui.close();
            }
            let own = target.own(net).clone();
            let library: Vec<Surface> = self.library().iter().filter(|s| !own.iter().any(|o| o.name == s.name)).cloned().collect();
            let builtin: Vec<Surface> = target.builtin().into_iter().filter(|s| !own.iter().any(|o| o.name == s.name)).collect();
            for (title, list, add) in [(t!("Custom"), own, false), (t!("Library"), library, true), (t!("Base game"), builtin, false)] {
                if list.is_empty() {
                    continue;
                }
                ui.label(RichText::new(title).weak().small());
                for s in list {
                    if self.row(ui, map, &s, *name == s.name, theme) {
                        *name = s.name.clone();
                        if add {
                            let base = map.base_dir();
                            target.own_mut(net).push(map_files(&s, |n| map.path_config().to_i3d_filename(&base, Path::new(n))));
                        }
                        ui.close();
                    }
                }
            }
        });
    }

    fn row(&mut self, ui: &mut egui::Ui, map: &MapDocument, s: &Surface, selected: bool, theme: &Theme) -> bool {
        let (rect, resp) = crate::panels::widgets::list_row(ui, 30.0, selected, Color32::TRANSPARENT, theme);
        let image = Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2(48.0, 24.0));
        if let Thumb::Ready(id) = self.small.get(ui.ctx(), &map.resolve_path(&s.diffuse), |p| load(p, 256)) {
            egui::Image::new((id, image.size())).uv(road_uv(s)).paint_at(ui, image);
        } else {
            ui.painter().rect_filled(image, 2.0, theme.bg_input.c());
        }
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(pos2(image.right() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, surface_label(&s.name), font, theme.text.c());
        resp.clicked()
    }

    /// Editor öffnen; mitgelieferte Beläge werden als Kopie bearbeitet.
    pub fn open(&mut self, s: &Surface, net: &Network) {
        let mut surface = s.clone();
        if !self.target.own(net).iter().any(|o| o.name == s.name) {
            surface.name = self.free_name(net);
        }
        self.editor = Some(Editor { surface, grip: None, pos: None });
    }

    fn free_name(&self, net: &Network) -> String {
        let taken = |n: &str| self.target.own(net).iter().chain(&self.target.builtin()).any(|o| o.name == n);
        let first = if self.target == Target::Road { t!("Own surface") } else { t!("own paving") };
        (1..).map(|i| format!("{first} {i}")).find(|n| !taken(n)).expect("endlos")
    }

    /// Leerer Belag, der die ganze Textur nutzt.
    fn create(&mut self, net: &Network) {
        let surface = Surface { name: self.free_name(net), repeat: if self.target == Target::Road { 16.0 } else { 2.0 }, ..Default::default() };
        self.editor = Some(Editor { surface, grip: None, pos: None });
    }

    /// Editorfenster; liefert den übernommenen Belag.
    pub fn show(&mut self, ctx: &egui::Context, map: &MapDocument, theme: &Theme) -> Option<Surface> {
        let mut e = self.editor.take()?;
        let mut pos = e.pos;
        let mut done = None;
        let (_, close) = dialog(ctx, if self.target == Target::Road { "road_surface" } else { "road_paving" }, if self.target == Target::Road { t!("Road surface") } else { t!("Paving") }, vec2(740.0, 540.0), &mut pos, Kind::Modal { dim: false }, theme, |ui| {
            egui::Panel::bottom("road_surface_footer").frame(bar(theme)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let s = &e.surface;
                    let ready = !s.name.trim().is_empty() && !s.diffuse.is_empty() && !self.target.builtin().iter().any(|b| b.name == s.name);
                    let ok = ui.add_enabled(ready, theme.primary_button(t!("Apply")).min_size(vec2(FOOTER_BUTTON, 0.0)));
                    if ok.on_disabled_hover_text(t!("An own name and a diffuse texture are required")).clicked() {
                        done = Some(true);
                    }
                    if ui.add(egui::Button::new(t!("Cancel")).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                        done = Some(false);
                    }
                });
            });
            egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(12)).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(vec2(IMAGE, ui.available_height()), |ui| ui.vertical(|ui| self.image(ui, map, &mut e, theme)));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        self.form(ui, map, &mut e.surface, theme);
                    });
                });
            });
        });
        e.pos = pos;
        match done {
            Some(true) => {
                e.surface.name = e.surface.name.trim().to_string();
                self.remember(map, &e.surface);
                Some(e.surface)
            }
            Some(false) => None,
            None if close => None,
            None => {
                self.editor = Some(e);
                None
            }
        }
    }

    /// Bild mit ziehbaren Bändern.
    fn image(&mut self, ui: &mut egui::Ui, map: &MapDocument, e: &mut Editor, theme: &Theme) {
        let (rect, resp) = ui.allocate_exact_size(vec2(IMAGE, IMAGE), egui::Sense::click_and_drag());
        let s = &mut e.surface;
        ui.painter().rect_filled(rect, 0.0, theme.bg_input.c());
        if !s.diffuse.is_empty() {
            match self.large.get(ui.ctx(), &map.resolve_path(&s.diffuse), |p| load(p, 1024)) {
                Thumb::Ready(id) => egui::Image::new((id, rect.size())).paint_at(ui, rect),
                state => {
                    let text = if state == Thumb::Missing { t!("Texture not readable") } else { t!("Loading …") };
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(14.0), theme.text_weak.c());
                }
            }
        }
        let horizontal = s.horizontal;
        let at = |v: f32| if horizontal { rect.top() + v * rect.height() } else { rect.left() + v * rect.width() };
        let mut bands = [Some(&mut s.road), s.edge.as_mut(), s.centre.as_mut()];
        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
        let value = pointer.map(|p| if horizontal { (p.y - rect.top()) / rect.height() } else { (p.x - rect.left()) / rect.width() }.clamp(0.0, 1.0));
        let near = value.and_then(|v| {
            let all = bands.iter().enumerate().flat_map(|(i, b)| b.iter().flat_map(move |b| [(i, 0, b[0]), (i, 1, b[1])]));
            all.map(|(i, k, x)| ((x - v).abs() * IMAGE, i, k)).filter(|x| x.0 < 8.0).min_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
        });
        if resp.drag_started() {
            e.grip = near.map(|n| (n.1, n.2));
        }
        if let (Some((i, k)), Some(v)) = (e.grip, value) {
            if let Some(b) = bands[i].as_mut() {
                b[k] = v;
            }
        }
        if resp.drag_stopped() {
            e.grip = None;
        }
        if near.is_some() || e.grip.is_some() {
            ui.ctx().set_cursor_icon(if horizontal { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal });
        }
        for (b, (name, color)) in bands.iter().zip(self.target.bands().into_iter().zip(COLORS)) {
            let Some(b) = b else { continue };
            let (lo, hi) = (at(b[0].min(b[1])), at(b[0].max(b[1])));
            let area = if horizontal { Rect::from_min_max(pos2(rect.left(), lo), pos2(rect.right(), hi)) } else { Rect::from_min_max(pos2(lo, rect.top()), pos2(hi, rect.bottom())) };
            ui.painter().rect_filled(area, 0.0, color.gamma_multiply(0.18));
            for v in [lo, hi] {
                let stroke = Stroke::new(2.0, color);
                if horizontal { ui.painter().hline(rect.x_range(), v, stroke) } else { ui.painter().vline(v, rect.y_range(), stroke) };
            }
            let p = area.left_top() + vec2(5.0, 3.0);
            ui.painter().text(p + vec2(1.0, 1.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), Color32::BLACK);
            ui.painter().text(p, egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), color);
        }
        ui.add_space(4.0);
        ui.label(RichText::new(t!("Move the edges of the colored bands on the texture.")).weak());
    }

    fn form(&mut self, ui: &mut egui::Ui, map: &MapDocument, s: &mut Surface, theme: &Theme) {
        group(ui, theme, t!("Texture"), |ui| {
            form_row(ui, LABEL, "Name", "", |ui| ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(f32::INFINITY)));
            for (k, label) in [t!("Diffuse"), t!("Normal"), t!("Specular")].into_iter().enumerate() {
                form_row(ui, LABEL, label, t!("Normal and specular next to the diffuse are used automatically."), |ui| {
                    let file = [&mut s.diffuse, &mut s.normal, &mut s.specular][k].clone();
                    let name = if file.is_empty() { t!("Choose file…") } else { file.rsplit('/').next().unwrap_or(&file) };
                    let b = ui.add(egui::Button::new(format!("{} {name}", icons::FOLDER_OPEN)).truncate().min_size(vec2(ui.available_width(), 0.0)));
                    if b.on_hover_text(if file.is_empty() { t!("dds or png") } else { file.as_str() }).clicked() {
                        self.choose(map, s, k);
                    }
                });
            }
        });
        group(ui, theme, t!("Position on the texture"), |ui| {
            form_row(ui, LABEL, t!("Driving direction in the image"), "", |ui| {
                ui.selectable_value(&mut s.horizontal, true, t!("{} Horizontal", icons::ARROWS_HORIZONTAL));
                ui.selectable_value(&mut s.horizontal, false, t!("{} Vertical", icons::ARROWS_VERTICAL));
            });
            number(ui, true, t!("Repeat (m)"), t!("The image covers this many meters of road once."), &mut s.repeat, 0.05, 0.5..=200.0);
            if self.target == Target::Road {
                ui.checkbox(&mut s.loose, t!("Loose (dirt, gravel)")).on_hover_text(t!("Wheel tracks follow the curve in junctions, and on asphalt the dirt lies over the lines. On dirt tracks this always applies."));
            }
            let road = self.target == Target::Road;
            let mut edge = s.edge.is_some();
            let (text, hint) = if road {
                (t!("Side strip from the texture"), t!("Own band for the edges, e.g. a frayed asphalt edge. The first edge of the band is outside."))
            } else {
                (t!("Curb from the texture"), t!("Own band for the edge to the carriageway. Off: the edge uses the border of the area."))
            };
            if ui.checkbox(&mut edge, text).on_hover_text(hint).changed() {
                if !road {
                    s.edge_width = 0.15;
                }
                s.edge = edge.then_some([s.road[0], s.road[0] + (s.road[1] - s.road[0]) * 0.15]);
            }
            number(ui, edge, if road { t!("Side strip (m)") } else { t!("Curb (m)") }, if road { t!("Width on the road.") } else { t!("Width of the top edge.") }, &mut s.edge_width, 0.02, 0.05..=10.0);
            if edge && ui.button(t!("{} Swap inside and outside", icons::SWAP)).clicked() {
                if let Some(b) = &mut s.edge {
                    b.swap(0, 1);
                }
            }
            if !road {
                return;
            }
            let mut centre = s.centre.is_some();
            if ui.checkbox(&mut centre, t!("Center strip from the texture")).on_hover_text(t!("Own band for the center, e.g. a seam or a painted line.")).changed() {
                let mid = (s.road[0] + s.road[1]) * 0.5;
                s.centre = centre.then_some([mid - 0.02, mid + 0.02]);
            }
            number(ui, centre, t!("Center strip (m)"), t!("Width on the road."), &mut s.centre_width, 0.02, 0.05..=10.0);
        });
    }

    fn choose(&mut self, map: &MapDocument, s: &mut Surface, slot: usize) {
        let mut d = crate::file_dialog::FileDialog::new().add_filter(t!("Texture"), &["dds", "png"]).set_title(t!("Choose texture"));
        if let Some(dir) = self.dir.clone().or_else(|| map.path().and_then(Path::parent).map(Path::to_path_buf)) {
            d = crate::file_dialog::with_dir(d, &dir);
        }
        let Some(p) = d.pick_file() else { return };
        self.dir = p.parent().map(Path::to_path_buf);
        let base = map.base_dir();
        let name = |p: &Path| map.path_config().to_i3d_filename(&base, p);
        match slot {
            0 => {
                s.diffuse = name(&p);
                s.normal = sibling(&p, "normal").map(|p| name(&p)).unwrap_or_default();
                s.specular = sibling(&p, "specular").map(|p| name(&p)).unwrap_or_default();
            }
            1 => s.normal = name(&p),
            _ => s.specular = name(&p),
        }
    }
}
