//! Fenster „Navigations Mesh erstellen“ (Erstellen → Navigations Mesh…) nach dem Vorbild des GE.

use std::sync::mpsc::{channel, Receiver, TryRecvError};

use super::*;
use crate::dialog::{bar, dialog, Kind};
use crate::mask_dialog::MaskDialog;
use crate::panels::widgets::{form_row, group, Message, FOOTER_BUTTON};
use crate::theme::Theme;
use scene::navmesh::{Animal, ANIMALS, BASEGAME_MASK, Cull, Geometry, Params, Sources, TerrainSource};
use scene::{NodeId, NodeKind, PlaneKind};

const LABEL: f32 = 190.0;
const GE_PRESET: &str = "GIANTS Editor";
/// Schrittweite und Beschriftung wie im GE.
const DETAIL: [(usize, &str); 4] = [(1, "100 %"), (2, "50 %"), (4, "25 %"), (8, "12,5 %")];

type Built = Result<scene::navmesh::NavMesh, String>;

struct Job {
    target: Option<NodeId>,
    params: Params,
    /// „12 Shape(s) und 8192 Terrain-Dreiecken“.
    input: String,
    warning: Option<String>,
    rx: Receiver<Built>,
}

pub(super) struct Dialog {
    pub open: bool,
    params: Params,
    mask: String,
    selected_only: bool,
    terrain: bool,
    detail: usize,
    cull: bool,
    layer: String,
    channels: String,
    message: Message,
    pos: Option<egui::Pos2>,
    job: Option<Job>,
    /// Offene Bit-Auswahl und ihr Feld.
    bits: Option<(Field, MaskDialog)>,
}

#[derive(Clone, Copy)]
enum Field {
    Mask,
    Channels,
}

impl Default for Dialog {
    fn default() -> Self {
        Self {
            open: false,
            params: Params::default(),
            mask: "ff".into(),
            selected_only: false,
            terrain: true,
            detail: 1,
            cull: true,
            layer: "infoLayer".into(),
            channels: "1".into(),
            message: Message::default(),
            pos: None,
            job: None,
            bits: None,
        }
    }
}

fn number(ui: &mut egui::Ui, label: &str, hint: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, speed: f32) {
    form_row(ui, LABEL, label, hint, |ui| {
        let size = [ui.available_width(), ui.spacing().interact_size.y];
        ui.add_sized(size, egui::DragValue::new(v).range(range).speed(speed).max_decimals(3));
    });
}

/// Hex-Feld mit „…“ für die Bit-Auswahl, liefert den Wert beim Klick darauf.
fn hex(ui: &mut egui::Ui, label: &str, hint: &str, text: &mut String) -> Option<u32> {
    let value = scene::attributes::parse_hex_input(text);
    form_row(ui, LABEL, label, hint, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let pick = ui.button("…").on_hover_text(t!("Set bits individually")).clicked();
            let color = value.is_none().then(|| ui.visuals().error_fg_color);
            ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY).text_color_opt(color));
            pick.then(|| value.unwrap_or(0))
        })
        .inner
    })
}

/// Bits, die ein Info-Layer hat. Ohne Layer in der Map alle.
fn layer_bits(map: &MapDocument, layer: &str) -> u32 {
    let def = map.plane_defs().into_iter().find(|d| d.kind == PlaneKind::Info && d.name == layer);
    def.map_or(u32::MAX, |d| 1u32.checked_shl(d.num_channels).map_or(u32::MAX, |b| b - 1))
}

/// Einziges ausgewähltes Navigationsmesh, das „Aktualisieren“ ersetzt.
fn selected_navmesh(map: &MapDocument) -> Option<NodeId> {
    let mut found = map.selection.nodes().iter().copied().filter(|&n| map.kind(n) == NodeKind::NavigationMesh);
    found.next().filter(|_| found.next().is_none())
}

fn selected_objects(map: &MapDocument) -> Vec<NodeId> {
    map.selection.nodes().iter().copied().filter(|&n| map.kind(n) != NodeKind::NavigationMesh).collect()
}

impl Dialog {
    /// Andere Map geöffnet: laufende Berechnung verwerfen, Einstellungen behalten.
    pub fn close(&mut self) {
        self.open = false;
        self.job = None;
        self.bits = None;
        self.message = Message::default();
    }

    fn sources(&self, map: &MapDocument) -> Option<Sources> {
        let mask = scene::attributes::parse_hex_input(&self.mask)?;
        let cull = match self.cull {
            true => Some(Cull { layer: self.layer.clone(), channels: scene::attributes::parse_hex_input(&self.channels)? }),
            false => None,
        };
        let roots = if self.selected_only { selected_objects(map) } else { Vec::new() };
        Some(Sources { mask, terrain: (self.terrain && !self.selected_only).then_some(TerrainSource { step: self.detail, cull }), roots })
    }

    fn start(&mut self, ctx: &egui::Context, map: &mut MapDocument, target: Option<NodeId>) {
        let Some(sources) = self.sources(map) else { return };
        let geometry: Geometry = match map.navmesh_geometry(&sources, target) {
            Ok(g) => g,
            Err(e) => return self.message.fail(t!("Navigation mesh: {e}")),
        };
        let mut input = t!("{} Shape(s)", geometry.shapes);
        if geometry.terrain_triangles > 0 {
            input += &t!(" and {} terrain triangles", geometry.terrain_triangles);
        }
        let warning = geometry.missing_layer.as_ref().map(|l| t!("Info layer “{l}” is missing, the whole terrain was used"));
        let (tx, rx) = channel();
        let (params, ctx) = (self.params, ctx.clone());
        crate::workers().spawn(move || {
            let _ = tx.send(geometry.build(&params).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        self.message = Message::default();
        self.job = Some(Job { target, params, input, warning, rx });
    }

    /// Fertiges Ergebnis übernehmen.
    fn poll(&mut self, map: &mut MapDocument) {
        let Some(job) = &self.job else { return };
        // Während eines Ziehvorgangs warten
        if map.in_transaction() {
            return;
        }
        let built = match job.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(t!("Calculation cancelled").into()),
            Ok(b) => b,
        };
        let job = self.job.take().expect("oben geprüft");
        let done = built.and_then(|b| map.set_navmesh(job.target, "NavMesh", &job.params, &b).map(|_| b).map_err(|e| e.to_string()));
        match done {
            Ok(b) => {
                let what = if job.target.is_some() { t!("updated") } else { t!("created") };
                self.message.ok(t!("Navigation mesh {what}: {} polygons, {:.0} m² from {}", b.polys.len(), b.area(), job.input));
                if let Some(w) = job.warning {
                    tracing::warn!("{}", t!("Navigation mesh: {w}"));
                }
            }
            Err(e) => self.message.fail(t!("Navigation mesh: {e}")),
        }
    }

    fn show(&mut self, ctx: &egui::Context, map: &mut MapDocument, theme: &Theme) {
        // Vor dem Fenster, damit Escape nur die Bit-Auswahl schließt
        if let Some((field, bits)) = &mut self.bits {
            if let Some(result) = bits.show(ctx, None, theme) {
                if let Some(v) = result {
                    *match field {
                        Field::Mask => &mut self.mask,
                        Field::Channels => &mut self.channels,
                    } = format!("{v:x}");
                }
                self.bits = None;
            }
        }
        let (mut close, mut create, mut update) = (false, false, false);
        let mut pos = self.pos.take();
        let size = egui::vec2(460.0, 832.0) * (theme.font_size / 13.0).max(1.0);
        let target = selected_navmesh(map);
        let has_terrain = map.terrain_node().is_some();
        let (_, dismissed) = dialog(ctx, "navmesh", t!("Create navigation mesh"), size, &mut pos, Kind::Floating, theme, |ui| {
            egui::Panel::bottom("navmesh-footer").frame(bar(theme)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let sources = self.sources(map);
                    let ready = self.job.is_none() && !map.in_transaction() && sources.is_some_and(|s| !self.selected_only || !s.roots.is_empty());
                    let size = egui::vec2(FOOTER_BUTTON, 0.0);
                    let why = if self.job.is_some() { t!("Calculation running") } else { t!("Check the masks or select objects") };
                    create = ui.add_enabled(ready, theme.primary_button(t!("Create")).min_size(size)).on_disabled_hover_text(why).clicked();
                    update = ui
                        .add_enabled(ready && target.is_some(), egui::Button::new(t!("Refresh")).min_size(size))
                        .on_hover_text(t!("Replaces the selected navigation mesh, name and place in the scenegraph stay"))
                        .on_disabled_hover_text(if target.is_none() { t!("Select exactly one navigation mesh for this") } else { why })
                        .clicked();
                    close = ui.add(egui::Button::new(t!("Close")).min_size(size)).clicked();
                });
            });
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(10).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    self.form(ui, map, theme, has_terrain);
                    let (ok, text) = match (&self.job, &self.message.0) {
                        (Some(j), _) => (true, t!("Calculating from {} …", j.input)),
                        (None, Some(m)) => m.clone(),
                        (None, None) => (true, t!("Sources are shapes with a matching “Build Nav Mesh Mask”, including invisible ones").into()),
                    };
                    ui.label(RichText::new(text).small().color(if ok { theme.text_weak.c() } else { theme.error.c() }));
                });
            });
        });
        self.pos = pos;
        if create || update {
            self.start(ctx, map, target.filter(|_| update));
        }
        self.open &= !(close || dismissed);
    }

    fn apply(&mut self, animal: Option<&Animal>) {
        self.params = match animal {
            Some(a) => a.params(self.params),
            None => Params::default(),
        };
        self.mask = format!("{:x}", if animal.is_some() { BASEGAME_MASK } else { 0xff });
    }

    fn presets(&mut self, ui: &mut egui::Ui) {
        let label = match ANIMALS.iter().find(|a| a.params(self.params) == self.params) {
            Some(a) => i18n::tr(a.label),
            None if self.params == Params::default() => GE_PRESET,
            None => t!("Custom"),
        };
        let hint = t!("Size of the animal type from the game's animals.xml, plus cell size, edge error and mask (fe) as in the base game barns. The region sizes stay.");
        form_row(ui, LABEL + 11.0, t!("Template"), hint, |ui| {
            let width = ui.available_width() - 11.0;
            egui::ComboBox::from_id_salt("navmesh-preset").width(width).selected_text(label).show_ui(ui, |ui| {
                if ui.selectable_label(label == GE_PRESET, GE_PRESET).clicked() {
                    self.apply(None);
                }
                for a in &ANIMALS {
                    if ui.selectable_label(label == i18n::tr(a.label), i18n::tr(a.label)).clicked() {
                        self.apply(Some(a));
                    }
                }
            });
        });
    }

    fn form(&mut self, ui: &mut egui::Ui, map: &MapDocument, theme: &Theme, has_terrain: bool) {
        self.presets(ui);
        let p = &mut self.params;
        group(ui, theme, t!("Rasterization"), |ui| {
            number(ui, t!("Cell size (m)"), t!("Smaller values follow the walls more closely but cost time and polygons. The base game barns use 0.15."), &mut p.cell_size, 0.02..=10.0, 0.01);
            number(ui, t!("Cell height (m)"), t!("Heights are rounded to this value"), &mut p.cell_height, 0.02..=10.0, 0.01);
        });
        group(ui, theme, t!("Agent"), |ui| {
            number(ui, t!("Height (m)"), t!("Lower passages are blocked"), &mut p.agent_height, 0.0..=50.0, 0.05);
            number(ui, t!("Radius (m)"), t!("This much distance is kept to walls and edges, plus one cell"), &mut p.agent_radius, 0.0..=50.0, 0.01);
            number(ui, t!("Max. climb (m)"), t!("Higher steps split the area. Rounded up to full cell heights."), &mut p.agent_max_climb, 0.0..=50.0, 0.05);
            number(ui, t!("Slope limit (°)"), t!("Steeper surfaces are not walkable and block their cells"), &mut p.agent_max_slope, 0.0..=90.0, 0.5);
        });
        group(ui, theme, t!("Regions and polygons"), |ui| {
            number(ui, t!("Min. region size (m²)"), t!("Smaller islands are dropped"), &mut p.min_region_size, 0.0..=1e6, 0.5);
            number(ui, t!("Merge up to (m²)"), t!("Smaller regions are merged into their neighbor"), &mut p.merge_region_size, 0.0..=1e6, 0.5);
            number(ui, t!("Max. edge length (m)"), t!("Longer outer edges are split, 0 = never"), &mut p.max_edge_length, 0.0..=1e4, 0.1);
            number(ui, t!("Max. edge error (cells)"), t!("Deviation allowed when straightening the borders"), &mut p.max_edge_error, 0.0..=100.0, 0.05);
        });
        group(ui, theme, t!("Sources"), |ui| {
            if let Some(v) = hex(ui, t!("Mask (hex)"), t!("Shapes whose “Build Nav Mesh Mask” has one of these bits. Only the lower eight bits count."), &mut self.mask) {
                self.bits = Some((Field::Mask, MaskDialog::nav_mesh(v)));
            }
            ui.checkbox(&mut self.selected_only, t!("Selected objects only"))
                .on_hover_text(t!("Selection including children, without terrain. The mask still applies. To refresh, also select the navigation mesh."));
            ui.add_enabled_ui(has_terrain && !self.selected_only, |ui| {
                ui.checkbox(&mut self.terrain, t!("Include terrain"));
                ui.add_enabled_ui(self.terrain, |ui| {
                    form_row(ui, LABEL, t!("Terrain detail"), t!("Share of the height points. Less is faster but less accurate."), |ui| {
                        let label = DETAIL.iter().find(|d| d.0 == self.detail).map_or("", |d| d.1);
                        egui::ComboBox::from_id_salt("navmesh-detail").width(ui.available_width()).selected_text(label).show_ui(ui, |ui| {
                            for (step, label) in DETAIL {
                                ui.selectable_value(&mut self.detail, step, label);
                            }
                        });
                    });
                    ui.checkbox(&mut self.cull, t!("Only where the info layer is set"))
                        .on_hover_text(t!("If the map lacks the layer, the whole terrain counts, as in the GIANTS Editor"));
                    ui.add_enabled_ui(self.cull, |ui| {
                        form_row(ui, LABEL, t!("Info layer"), "", |ui| {
                            egui::ComboBox::from_id_salt("navmesh-layer").width(ui.available_width()).selected_text(&self.layer).show_ui(ui, |ui| {
                                for d in map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Info) {
                                    ui.selectable_value(&mut self.layer, d.name.clone(), d.name);
                                }
                            });
                        });
                        if let Some(v) = hex(ui, t!("Channels (hex)"), t!("At least one of these bits must be set"), &mut self.channels) {
                            self.bits = Some((Field::Channels, MaskDialog::new(t!("Info layer channels"), v, layer_bits(map, &self.layer))));
                        }
                    });
                });
            });
        });
    }
}

impl BetterGeApp {
    /// Fenster zeigen und fertige Berechnungen übernehmen.
    pub(super) fn show_navmesh(&mut self, ctx: &egui::Context) {
        let Some(o) = &mut self.panels.open else { return };
        self.navmesh.poll(&mut o.map);
        if self.navmesh.open {
            self.navmesh.show(ctx, &mut o.map, &self.panels.theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish(d: &mut Dialog, map: &mut MapDocument) -> (bool, String) {
        while d.job.is_some() {
            d.poll(map);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        d.message.0.clone().unwrap()
    }

    #[test]
    fn animal_presets_keep_the_region_settings() {
        let mut d = Dialog::default();
        d.params.min_region_size = 3.0;
        d.apply(Animal::find("cow"));
        assert_eq!((d.params.agent_radius, d.params.cell_size, d.params.min_region_size), (0.9, 0.15, 3.0));
        assert_eq!(d.mask, "fe");
        d.apply(None);
        assert_eq!((d.params, d.mask.as_str()), (Params::default(), "ff"));
        // Jede Vorlage ist an ihren Werten erkennbar
        for a in &ANIMALS {
            d.apply(Some(a));
            assert_eq!(ANIMALS.iter().filter(|b| b.params(d.params) == d.params).count(), 1, "{}", a.key);
        }
    }

    #[test]
    fn create_then_update_the_selected_navmesh() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../scene/tests/navmesh/objects.i3d");
        let mut map = MapDocument::open(path).unwrap();
        let ctx = egui::Context::default();
        let mut d = Dialog { mask: "1".into(), ..Dialog::default() };
        d.start(&ctx, &mut map, None);
        let (ok, text) = finish(&mut d, &mut map);
        assert!(ok && text.contains("created"), "{text}");
        let n = selected_navmesh(&map).expect("neu und ausgewählt");
        let before = map.navmesh(n).unwrap().polys.len();
        assert!(before > 1);

        // Nur ein Objekt, dazu das Navigationsmesh ausgewählt
        d.selected_only = true;
        map.selection.set([map.find_by_name("mask1").unwrap(), n]);
        d.start(&ctx, &mut map, Some(n));
        let (ok, text) = finish(&mut d, &mut map);
        assert!(ok && text.contains("updated: 1 polygons"), "{text}");
        assert_eq!(map.navmesh(n).unwrap().polys.len(), 1);

        assert_eq!(layer_bits(&map, "fehlt"), u32::MAX);
        d.mask = "zz".into();
        assert!(d.sources(&map).is_none(), "ungültige Maske");
        d.mask = "80".into();
        map.selection.set([map.find_by_name("mask1").unwrap()]);
        d.start(&ctx, &mut map, None);
        assert!(!finish(&mut d, &mut map).0, "nichts passt zur Maske");
    }
}
