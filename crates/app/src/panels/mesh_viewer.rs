//! Fenster „Mesh-Viewer“: Mesh des ausgewählten Shapes in eigener 3D- und UV-Ansicht, Kennzahlen, Prüfungen und
//! Tabellen der Vertices und Dreiecke mit gemeinsamer Auswahl. Rein lesend.
//!
//! Gerechnet wird nur, wenn sich das Mesh ändert (große im Hintergrund, [`MeshData`]), gezeichnet nur, wenn sich das
//! Bild ändert.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Color32, RichText};
use eframe::egui_wgpu::{wgpu, RenderState};
use egui_phosphor::regular as icons;
use render::glam::{Mat4, Vec2, Vec3};
use render::mesh_view::{Draw, MeshView, Segments, What};
use scene::mesh_info::{Element, MeshInfo, Severity};
use scene::{MapDocument, NodeId};

use super::widgets::{group, Thumb, Thumbs};
use crate::mesh_data::{MeshData, Orbit, Selection, UvView};
use crate::theme::Theme;

/// Bis zu dieser Größe wird sofort gerechnet (wenige Millisekunden), sonst im Hintergrund.
const INSTANT: usize = 20_000;
/// So viele ausgewählte Dreiecke bekommen Umrisse, darüber nur Flächen.
const MAX_OUTLINES: usize = 50_000;
const TEXTURE_SIZE: u32 = 1024;
const INFO_WIDTH: f32 = 320.0;
/// Ab dieser Breite stehen Kennzahlen, Ansichten und Tabelle nebeneinander.
const WIDE: f32 = 820.0;

/// Gut unterscheidbare Farben der Subsets (danach von vorn).
const SUBSET_COLORS: [[u8; 3]; 10] = [
    [92, 148, 230], [236, 142, 64], [98, 184, 110], [218, 92, 96], [156, 124, 214], [222, 196, 82], [82, 188, 196], [214, 122, 178], [150, 118, 92], [160, 172, 184],
];
const NORMAL_COLOR: [f32; 4] = [0.35, 0.65, 1.0, 1.0];
const TANGENT_COLOR: [f32; 4] = [1.0, 0.45, 0.4, 1.0];
/// Auswahl: hebt sich von allen Subset-Farben ab (die Akzentfarbe nicht immer), Punkte mit dunklem Rand.
const SELECTION_COLOR: Color32 = Color32::from_rgb(255, 255, 50);
const POINT: f32 = 7.0;
const POINT_BORDER: f32 = 10.0;

pub fn subset_color(s: usize) -> Color32 {
    let [r, g, b] = SUBSET_COLORS[s % SUBSET_COLORS.len()];
    Color32::from_rgb(r, g, b)
}

fn rgba(c: Color32, alpha: f32) -> [f32; 4] {
    let [r, g, b, _] = c.to_normalized_gamma_f32();
    [r, g, b, alpha]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shading {
    #[default]
    Subsets,
    Shaded,
    Wireframe,
    VertexColors,
    Normals,
    Tangents,
}

impl Shading {
    const ALL: [Shading; 6] = [Shading::Subsets, Shading::Shaded, Shading::Wireframe, Shading::VertexColors, Shading::Normals, Shading::Tangents];

    fn label(self) -> &'static str {
        match self {
            Shading::Subsets => t!("Subsets"),
            Shading::Shaded => t!("Shaded"),
            Shading::Wireframe => t!("Wireframe"),
            Shading::VertexColors => t!("Vertex Colors"),
            Shading::Normals => t!("Normals"),
            Shading::Tangents => t!("Tangents"),
        }
    }

    fn available(self, info: &MeshInfo) -> bool {
        match self {
            Shading::VertexColors => info.vertex_colors,
            Shading::Normals => info.normals,
            Shading::Tangents => info.tangents,
            _ => true,
        }
    }

    /// Farben aus den Vertexdaten; `None` = eine Farbe je Fläche.
    fn vertex_colors(self, data: &MeshData) -> Option<Vec<[u8; 4]>> {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let direction = |v: &[f32]| [byte(v[0] * 0.5 + 0.5), byte(v[1] * 0.5 + 0.5), byte(v[2] * 0.5 + 0.5), 255];
        match self {
            Shading::VertexColors => Some(data.mesh.colors.as_ref()?.iter().map(|c| [byte(c[0]), byte(c[1]), byte(c[2]), 255]).collect()),
            Shading::Normals => data.info.normals.then(|| data.normals.iter().map(|n| direction(n)).collect()),
            Shading::Tangents => Some(data.mesh.tangents.as_ref()?.iter().map(|t| direction(t)).collect()),
            _ => None,
        }
    }
}

/// Seite des schmalen Fensters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    Info,
    #[default]
    Model,
    Uv,
    Table,
}

/// Wofür [`MeshData`] berechnet wurde.
struct Source {
    node: NodeId,
    /// (shapeId, `content_revision`): gleich = Mesh sicher unverändert.
    content: (u32, u64),
    mesh: Arc<shapes::Mesh>,
    cx: scene::mesh_info::MeshContext,
}

/// Alles, wovon ein Bild abhängt.
#[derive(Clone, PartialEq)]
struct Frame {
    size: [u32; 2],
    view_proj: Mat4,
    eye: Vec3,
    clear: [f32; 4],
    draws: Vec<Draw>,
    /// Stand der hochgeladenen Daten.
    uploads: u64,
}

/// Bild einer Ansicht auf der GPU und was dafür schon hochgeladen ist.
#[derive(Default)]
struct View {
    mesh: Option<MeshView>,
    texture: Option<egui::TextureId>,
    frame: Option<Frame>,
    uploads: u64,
    /// (Datenstand, UV-Satz)
    loaded: Option<(u64, usize)>,
    colors: Option<Shading>,
    normals: bool,
    tangents: bool,
    selection: u64,
}

impl View {
    /// Zeichnet, falls nötig, und gibt das Bild zurück.
    fn render(&mut self, rs: &RenderState, mut frame: Frame) -> Option<egui::TextureId> {
        frame.uploads = self.uploads;
        if self.frame.as_ref() != Some(&frame) {
            let view = self.mesh.as_mut()?;
            let resized = view.render(&rs.device, &rs.queue, frame.size, frame.view_proj, frame.eye, frame.clear, &frame.draws);
            let (_, image) = view.texture()?;
            match self.texture {
                None => self.texture = Some(rs.renderer.write().register_native_texture(&rs.device, image, wgpu::FilterMode::Linear)),
                Some(id) if resized => rs.renderer.write().update_egui_texture_from_wgpu_texture(&rs.device, image, wgpu::FilterMode::Linear, id),
                Some(_) => {}
            }
            self.frame = Some(frame);
        }
        self.texture
    }
}

#[derive(Default)]
pub struct MeshViewerState {
    /// Fehlt ohne wgpu (dann nur Tabellen und Kennzahlen).
    gpu: Option<RenderState>,
    /// (Node, Revision) der letzten Prüfung, ob sich etwas geändert hat.
    checked: Option<(NodeId, u64)>,
    error: Option<String>,
    source: Option<Source>,
    pending: Option<Receiver<MeshData>>,
    data: Option<Arc<MeshData>>,
    /// Zählt jedes neue [`MeshData`].
    generation: u64,

    shading: Shading,
    wire: bool,
    normals: bool,
    tangents: bool,
    /// Nur dieses Subset zeigen.
    subset: Option<usize>,
    uv_set: usize,
    /// Slot der Textur hinter den UVs.
    texture: Option<String>,
    images: Thumbs,
    camera: Orbit,
    uv: UvView,
    fit_model: bool,
    fit_uv: bool,

    selection: Selection,
    /// Zählt jede Änderung der Auswahl.
    selection_stamp: u64,
    /// Tabelle zur Auswahl scrollen.
    reveal: bool,
    only_selected: bool,
    page: Page,
    model_view: View,
    uv_image: View,
}

/// Der eine ausgewählte Node oder der Grund, warum nichts gezeigt wird.
fn target(map: &MapDocument) -> Result<NodeId, String> {
    match map.selection.nodes() {
        [] => Err(t!("No object selected. Choose a shape in the scenegraph or in the viewport.").into()),
        [node] if map.is_node(*node) => Ok(*node),
        [_] => Err(t!("The selected object no longer exists.").into()),
        nodes => Err(t!("{} objects selected. The mesh viewer shows exactly one shape.", nodes.len())),
    }
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

impl MeshViewerState {
    pub fn new(gpu: Option<RenderState>) -> Self {
        Self { gpu, ..Default::default() }
    }

    /// Andere Map geöffnet: Ansichtseinstellungen bleiben.
    pub fn reset(&mut self) {
        let old = std::mem::take(self);
        *self = Self {
            gpu: old.gpu,
            generation: old.generation,
            selection_stamp: old.selection_stamp + 1,
            shading: old.shading,
            wire: old.wire,
            normals: old.normals,
            tangents: old.tangents,
            texture: old.texture,
            page: old.page,
            model_view: old.model_view,
            uv_image: old.uv_image,
            ..Default::default()
        };
    }

    /// Daten zur Auswahl holen; `Err` = Meldung statt Anzeige.
    fn refresh(&mut self, ctx: &egui::Context, map: &MapDocument) -> Result<(), String> {
        let node = target(map)?;
        if self.checked != Some((node, map.revision())) {
            self.checked = Some((node, map.revision()));
            self.error = self.reload(ctx, map, node).err();
        }
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        match self.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(data)) => self.install(data),
            Some(Err(TryRecvError::Disconnected)) => {
                self.pending = None;
                self.error = Some(t!("The mesh could not be analyzed (see log).").into());
            }
            _ => {}
        }
        Ok(())
    }

    fn reload(&mut self, ctx: &egui::Context, map: &MapDocument, node: NodeId) -> Result<(), String> {
        let mesh = map.mesh_source(node).inspect_err(|_| {
            self.source = None;
            self.pending = None;
            self.data = None;
            self.selection.clear();
            self.selection_stamp += 1;
        })?;
        let cx = map.mesh_context(node);
        let content = (mesh.id, map.content_revision());
        if let Some(s) = self.source.as_mut().filter(|s| s.node == node && s.cx == cx) {
            if s.content == content || *s.mesh == *mesh {
                s.content = content;
                return Ok(());
            }
        }
        // Nach einer Bearbeitung desselben Shapes bleiben Kamera und Auswahl
        let same = self.source.as_ref().is_some_and(|s| s.node == node && s.mesh.positions.len() == mesh.positions.len() && s.mesh.indices.len() == mesh.indices.len());
        if !same {
            self.data = None;
            self.subset = None;
            let element = self.selection.element;
            self.selection.set(element, Vec::new());
            self.selection_stamp += 1;
            self.images = Thumbs::default();
            self.images.options = egui::TextureOptions::LINEAR_REPEAT;
            (self.fit_model, self.fit_uv) = (true, true);
        }
        let mesh = Arc::new(mesh.clone());
        self.source = Some(Source { node, content, mesh: mesh.clone(), cx: cx.clone() });
        self.pending = None;
        if mesh.positions.len() <= INSTANT && mesh.indices.len() <= 6 * INSTANT {
            self.install(MeshData::new(mesh, cx));
        } else {
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            crate::workers().spawn(move || {
                let _ = tx.send(MeshData::new(mesh, cx));
                ctx.request_repaint();
            });
            self.pending = Some(rx);
        }
        Ok(())
    }

    fn install(&mut self, data: MeshData) {
        if !self.shading.available(&data.info) {
            self.shading = Shading::default();
        }
        if data.uvs(self.uv_set).is_none() {
            self.uv_set = data.info.uv_sets.first().map_or(0, |u| u.index);
        }
        self.pending = None;
        self.data = Some(Arc::new(data));
        self.generation += 1;
    }

    fn select(&mut self, element: Element, items: Vec<u32>) {
        self.selection.set(element, items);
        self.selection_stamp += 1;
        self.reveal = true;
    }

    /// Klick auf ein Element (oder ins Leere) in einer der Ansichten oder der Tabelle.
    fn click(&mut self, hit: Option<u32>, modifiers: egui::Modifiers, reveal: bool) {
        match hit {
            Some(i) => self.selection.click(i, modifiers.command, modifiers.shift),
            None if modifiers.command || modifiers.shift => return,
            None => self.selection.clear(),
        }
        self.selection_stamp += 1;
        self.reveal = reveal && hit.is_some();
    }

    /// Subset, dessen Material hinter den UVs liegt: das gezeigte, sonst das erste mit Texturen.
    fn textured_subset(&self, data: &MeshData) -> Option<usize> {
        self.subset.or_else(|| data.info.subsets.iter().position(|s| s.material.textured))
    }

    /// Texturen des Materials: (Slot, Datei).
    fn textures(&self, map: &MapDocument, data: &MeshData) -> Vec<(String, PathBuf)> {
        let material = self.textured_subset(data).and_then(|s| map.material(data.info.subsets.get(s)?.material.id?));
        let Some(m) = material else { return Vec::new() };
        let name = |slot: &str| match slot {
            "Texture" => t!("Diffuse").to_string(),
            "Normalmap" => t!("Normal").into(),
            "Glossmap" => t!("Specular").into(),
            other => other.trim_end_matches("map").into(),
        };
        let slots = m.textures.iter().filter(|t| t.slot != "Custommap").map(|t| (name(&t.slot), t.file_id));
        let custom = m.custom_maps.iter().map(|c| (c.name.clone(), c.file_id));
        slots.chain(custom).filter_map(|(slot, id)| Some((slot, map.file(id)?.path.clone()))).collect()
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut MeshViewerState, map: Option<&MapDocument>, theme: &Theme) {
    let message = |ui: &mut egui::Ui, text: &str| {
        ui.centered_and_justified(|ui| ui.label(RichText::new(text).color(theme.text_weak.c())));
    };
    let Some(map) = map else { return message(ui, t!("No I3D loaded")) };
    if let Err(e) = st.refresh(ui.ctx(), map) {
        return message(ui, &e);
    }
    let Some(data) = st.data.clone() else { return message(ui, t!("Analyzing mesh …")) };
    if data.positions.is_empty() {
        return message(ui, t!("The mesh is empty."));
    }

    if ui.available_width() >= WIDE {
        egui::Panel::left(egui::Id::new("mesh-info"))
            .resizable(true)
            .default_size(INFO_WIDTH)
            .size_range(240.0..=460.0)
            .frame(egui::Frame::new().inner_margin(6))
            .show(ui, |ui| info(ui, st, &data, theme));
        egui::Panel::bottom(egui::Id::new("mesh-table"))
            .resizable(true)
            .default_size(ui.available_height() * 0.36)
            .size_range(90.0..=(ui.available_height() - 160.0).max(91.0))
            .frame(egui::Frame::new().inner_margin(6))
            .show(ui, |ui| table(ui, st, &data, theme));
        egui::Frame::new().inner_margin(6).show(ui, |ui| {
            ui.columns(2, |c| {
                model(&mut c[0], st, &data, theme);
                uv(&mut c[1], st, map, &data, theme);
            });
        });
    } else {
        egui::Frame::new().inner_margin(6).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (page, label) in [(Page::Model, "3D"), (Page::Uv, "UV"), (Page::Table, t!("Table")), (Page::Info, t!("Key figures"))] {
                    ui.selectable_value(&mut st.page, page, label);
                }
            });
            match st.page {
                Page::Info => info(ui, st, &data, theme),
                Page::Model => model(ui, st, &data, theme),
                Page::Uv => uv(ui, st, map, &data, theme),
                Page::Table => table(ui, st, &data, theme),
            }
        });
    }
}

// ------------------------------------------------------------------ Kennzahlen und Prüfungen

fn info(ui: &mut egui::Ui, st: &mut MeshViewerState, data: &MeshData, theme: &Theme) {
    egui::ScrollArea::vertical().id_salt("mesh-info-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let i = &data.info;
        group(ui, theme, "Mesh", |ui| numbers(ui, i));
        // vor den Subsets, sonst schieben Fahrzeuge mit vielen Subsets sie aus dem Bild
        group(ui, theme, t!("Checks"), |ui| checks(ui, st, data, theme));
        group(ui, theme, &t!("Subsets ({})", i.subsets.len()), |ui| subsets(ui, st, data, theme));
        if !i.bones.is_empty() {
            group(ui, theme, &t!("Bones ({})", i.bones.len()), |ui| {
                let row = ui.text_style_height(&egui::TextStyle::Body);
                egui::ScrollArea::vertical().id_salt("mesh-bones").max_height(160.0).auto_shrink([false, true]).show_rows(ui, row, i.bones.len(), |ui, rows| {
                    for b in &i.bones[rows] {
                        let name = b.name.as_deref().unwrap_or(t!("Node missing"));
                        entry(ui, &format!("{} · {name}", b.index), &t!("{} vertices", thousands(b.vertices as usize)), "");
                    }
                });
            });
        }
    });
}

/// Zeile „Beschriftung … Wert“ über die ganze Breite.
fn entry(ui: &mut egui::Ui, label: &str, value: &str, hint: &str) {
    let r = ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let value = ui.add(egui::Label::new(value).truncate());
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(label).weak()).truncate());
            });
            value
        })
        .inner
    });
    if !hint.is_empty() {
        r.inner.on_hover_text(hint);
    }
}

fn numbers(ui: &mut egui::Ui, i: &MeshInfo) {
    ui.spacing_mut().item_spacing.y = 3.0;
    let yes = |b: bool| if b { t!("yes") } else { t!("no") };
    let meters = |v: [f32; 3]| v.map(|v| format!("{v:.3}")).join(" × ");
    let size = [0, 1, 2].map(|k| i.bounds_max[k] - i.bounds_min[k]);
    let corners = t!("from {}\nto {}", i.bounds_min.map(|v| format!("{v:.4}")).join(", "), i.bounds_max.map(|v| format!("{v:.4}")).join(", "));
    entry(ui, "Name", &format!("{} ({})", i.name, i.shape_id), t!("Name and shapeId in the shapes file"));
    match i.kind {
        "tree" => entry(ui, t!("Kind"), t!("Tree (LOD 0)"), ""),
        "treeAttachments" => entry(ui, t!("Kind"), t!("Tree: branches and leaves"), ""),
        _ => {}
    }
    entry(ui, "Vertices", &thousands(i.vertices), "");
    entry(ui, t!("Triangles"), &thousands(i.triangles), "");
    entry(ui, t!("Size X × Y × Z (m)"), &meters(size), &corners);
    if let Some([x, y, z, r]) = i.bounding_sphere {
        entry(ui, t!("Bounding sphere (m)"), &format!("r = {r:.3}"), &t!("Center {x:.4}, {y:.4}, {z:.4} (stored value, used for culling among other things)"));
    }
    let uv: Vec<String> = i.uv_sets.iter().map(|u| format!("UV{}", u.index + 1)).collect();
    let ranges = i.uv_sets.iter().map(|u| t!("UV{}: U {:.3} to {:.3}, V {:.3} to {:.3}", u.index + 1, u.min[0], u.max[0], u.min[1], u.max[1]));
    entry(ui, t!("UV sets"), &if uv.is_empty() { t!("none##count").into() } else { uv.join(", ") }, &ranges.collect::<Vec<_>>().join("\n"));
    entry(ui, t!("Normals / tangents"), &format!("{} / {}", yes(i.normals), yes(i.tangents)), "");
    entry(ui, t!("Vertex Colors"), yes(i.vertex_colors), "");
    let (skin, hint) = match i.skin {
        "weighted" => ("gewichtet", t!("Up to four bones per vertex")),
        "singleBlend" => (t!("one bone per vertex"), ""),
        "merged" => (t!("Merge Group"), t!("Each vertex is in the space of its bone. The view assembles the parts with the current position of the bones, the table shows the stored values.")),
        _ => (t!("no"), ""),
    };
    entry(ui, t!("Skin"), skin, hint);
    let body = match i.rigid_body {
        "static" => "Static",
        "dynamic" => "Dynamic",
        "kinematic" => "Kinematic",
        _ => t!("none##rigid body"),
    };
    entry(ui, t!("Rigid Body"), body, "");
    let collision: Vec<String> = i
        .collision
        .iter()
        .map(|c| {
            let kind = match c.kind {
                "triangleMesh" => t!("Triangles").into(),
                "convexHull" => t!("convex hull").into(),
                _ => t!("unknown 0x{:x}", c.flags),
            };
            format!("{kind} ({:.1} kB)", c.bytes as f32 / 1024.0)
        })
        .collect();
    entry(ui, t!("Collision data"), &if collision.is_empty() { t!("none##count").into() } else { collision.join(", ") }, t!("Stored in the shapes file. Better GE adds missing data when saving if the shape needs it."));
    entry(ui, t!("Options"), &format!("0x{:x}", i.options), &t!("{}\n“?” = meaning only assumed", i.option_names.join(", ")));
}

fn subsets(ui: &mut egui::Ui, st: &mut MeshViewerState, data: &MeshData, theme: &Theme) {
    ui.spacing_mut().item_spacing.y = 2.0;
    if ui.selectable_label(st.subset.is_none(), t!("Show all")).clicked() {
        st.subset = None;
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    for (k, s) in data.info.subsets.iter().enumerate() {
        let (rect, r) = super::widgets::list_row(ui, ui.spacing().interact_size.y, st.subset == Some(k), Color32::TRANSPARENT, theme);
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(egui::Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(11.0, 11.0)), 2, subset_color(k));
        let count = p.text(pos2(rect.right() - 5.0, rect.center().y), egui::Align2::RIGHT_CENTER, thousands(s.triangles as usize), font.clone(), theme.text_weak.c());
        let name = if s.material.name.is_empty() { t!("Material missing") } else { &s.material.name };
        let color = if s.material.name.is_empty() { theme.warn.c() } else { theme.text.c() };
        p.with_clip_rect(rect.with_max_x(count.left() - 6.0)).text(pos2(rect.left() + 23.0, rect.center().y), egui::Align2::LEFT_CENTER, format!("{k} · {name}"), font.clone(), color);
        let density = s.uv_densities.iter().map(|d| format!("{d:.4}")).collect::<Vec<_>>().join(", ");
        let slot = if s.slot_name.is_empty() { "–" } else { &s.slot_name };
        let id = s.material.id.map_or("–".into(), |id| id.to_string());
        let r = r.on_hover_text(t!("Material: {name} (ID {id})\nSlot name: {slot}\n{} vertices from {}, {} triangles from {}\nUV density: {density}\nClick shows only this subset",
            thousands(s.vertices as usize), s.first_vertex, thousands(s.triangles as usize), s.first_triangle
        ));
        if r.clicked() {
            st.subset = (st.subset != Some(k)).then_some(k);
        }
    }
}

fn checks(ui: &mut egui::Ui, st: &mut MeshViewerState, data: &MeshData, theme: &Theme) {
    if data.info.checks.is_empty() {
        ui.label(RichText::new(t!("{} Nothing unusual", icons::CHECK)).color(theme.success.c()));
        return;
    }
    ui.spacing_mut().item_spacing.y = 2.0;
    for c in &data.info.checks {
        let (icon, color) = match c.severity {
            Severity::Error => (icons::X_CIRCLE, theme.error.c()),
            Severity::Warning => (icons::WARNING, theme.warn.c()),
            Severity::Hint => (icons::INFO, theme.text_weak.c()),
        };
        let selected = st.selection.element == c.element && st.selection.items() == c.items;
        let text = format!("{icon}  {}: {}", c.text, thousands(c.items.len()));
        let button = egui::Button::new(RichText::new(text).color(color)).wrap().frame(selected).selected(selected).min_size(vec2(ui.available_width(), 0.0));
        if ui.add(button).on_hover_text(t!("Click selects the spots and brings them into view")).clicked() {
            st.subset = None;
            st.select(c.element, c.items.clone());
            (st.fit_model, st.fit_uv) = (true, true);
        }
    }
}

// ------------------------------------------------------------------ Ansichten

/// Kopfzeile einer Ansicht: Bedienelemente links, „Einpassen“ rechts.
fn header(ui: &mut egui::Ui, fit: &mut bool, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let hint = t!("Brings the selection into view, or the whole mesh without a selection (also double-click)");
            *fit |= ui.button(icons::CORNERS_OUT).on_hover_text(hint).clicked();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), add);
        });
    });
}

/// Fläche einer Ansicht samt Größe in Punkten und Pixeln.
fn canvas(ui: &mut egui::Ui) -> (egui::Response, Vec2, [u32; 2]) {
    let area = ui.available_size().max(vec2(40.0, 40.0));
    let r = ui.allocate_response(area, egui::Sense::click_and_drag());
    let ppp = ui.ctx().pixels_per_point();
    (r, Vec2::new(area.x, area.y), [area.x, area.y].map(|v| (v * ppp).round().max(1.0) as u32))
}

fn local(r: &egui::Response, p: egui::Pos2) -> Vec2 {
    let d = p - r.rect.min;
    Vec2::new(d.x, d.y)
}

fn scroll_over(ui: &egui::Ui, r: &egui::Response) -> Option<(f32, Vec2)> {
    let p = r.hover_pos()?;
    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
    (scroll != 0.0).then(|| (scroll, local(r, p)))
}

fn element_name(e: Element) -> &'static str {
    match e {
        Element::Vertex => t!("Vertex"),
        Element::Triangle => t!("Triangle"),
    }
}

fn model(ui: &mut egui::Ui, st: &mut MeshViewerState, data: &Arc<MeshData>, theme: &Theme) {
    let mut fit = std::mem::take(&mut st.fit_model);
    header(ui, &mut fit, |ui| {
        egui::ComboBox::from_id_salt("mesh-shading").width(110.0).selected_text(st.shading.label()).show_ui(ui, |ui| {
            for s in Shading::ALL {
                ui.add_enabled_ui(s.available(&data.info), |ui| {
                    ui.selectable_value(&mut st.shading, s, s.label()).on_disabled_hover_text(t!("The mesh does not have this data"));
                });
            }
        });
        let wire = st.shading != Shading::Wireframe;
        ui.add_enabled_ui(wire, |ui| ui.toggle_value(&mut st.wire, icons::GRID_NINE).on_hover_text(t!("Show edges")));
        ui.add_enabled_ui(data.info.normals, |ui| ui.toggle_value(&mut st.normals, "N").on_hover_text(t!("Normals as lines")));
        ui.add_enabled_ui(data.info.tangents, |ui| ui.toggle_value(&mut st.tangents, "T").on_hover_text(t!("Tangents as lines")));
    });
    let (r, size, pixels) = canvas(ui);
    fit |= r.double_clicked();
    if fit {
        let selected = data.bounds_of(st.selection.element, st.selection.items());
        let all = (Vec3::from(data.info.bounds_min), Vec3::from(data.info.bounds_max));
        let subset = || {
            let items: Vec<u32> = data.triangle_range(Some(st.subset?)).collect();
            data.bounds_of(Element::Triangle, &items)
        };
        // Einzelne Stellen mit etwas Umgebung zeigen
        let whole = (all.1 - all.0).length();
        let around = selected.map(|(lo, hi)| {
            let margin = Vec3::splat((whole * 0.03 - (hi - lo).length() * 0.5).max(0.0));
            (lo - margin, hi + margin)
        });
        st.camera.fit(around.or_else(subset).unwrap_or(all), size);
    }
    let shift = ui.input(|i| i.modifiers.shift);
    if r.dragged_by(egui::PointerButton::Primary) && !shift {
        st.camera.rotate(Vec2::new(r.drag_delta().x, r.drag_delta().y));
    } else if r.dragged() {
        st.camera.pan(Vec2::new(r.drag_delta().x, r.drag_delta().y), size);
    }
    if let Some((scroll, _)) = scroll_over(ui, &r) {
        st.camera.zoom(scroll);
    }
    if let Some(p) = r.interact_pointer_pos().filter(|_| r.clicked() && !r.double_clicked()) {
        let mouse = local(&r, p);
        let hit = match st.selection.element {
            Element::Vertex => data.pick_vertex(st.subset, &st.camera, size, mouse),
            Element::Triangle => data.pick_triangle(st.subset, st.camera.eye(), st.camera.ray(size, mouse)).map(|h| h.0),
        };
        st.click(hit, ui.input(|i| i.modifiers), true);
    }
    let r = r.on_hover_cursor(egui::CursorIcon::Crosshair);

    let subsets = shown(st.subset, data);
    let mut draws = Vec::new();
    let vertex_colors = matches!(st.shading, Shading::VertexColors | Shading::Normals | Shading::Tangents);
    if st.shading != Shading::Wireframe {
        for &s in &subsets {
            let range = data.index_range(s);
            let color = if st.shading == Shading::Subsets { rgba(subset_color(s.unwrap_or(0)), 1.0) } else { [0.72, 0.73, 0.75, 1.0] };
            let what = What::Fill { first: range.start, count: range.len() as u32 };
            draws.push(Draw { lit: !vertex_colors, vertex_colors, ..Draw::new(what, color) });
        }
    }
    if st.wire || st.shading == Shading::Wireframe {
        let color = if st.shading == Shading::Wireframe { rgba(theme.text.c(), if data.info.triangles > 20_000 { 0.3 } else { 0.8 }) } else { [0.0, 0.0, 0.0, 0.55] };
        draws.extend(edge_draws(data, &subsets, |_| color));
    }
    if st.normals && data.info.normals {
        draws.push(Draw::new(What::Segments(Segments::Normals), NORMAL_COLOR));
    }
    if st.tangents && data.info.tangents {
        draws.push(Draw::new(What::Segments(Segments::Tangents), TANGENT_COLOR));
    }
    // Auswahl: verdeckte Stellen schwach, sichtbare kräftig
    let ppp = ui.ctx().pixels_per_point();
    for (through, strength) in [(true, 0.35), (false, 1.0)] {
        draws.extend(selection_draws(ppp).map(|(what, color, alpha)| Draw { through, ..Draw::new(what, rgba(color, alpha * strength)) }));
    }
    let frame = Frame { size: pixels, view_proj: st.camera.view_proj(size), eye: st.camera.eye(), clear: rgba(theme.bg_input.c(), 1.0), draws, uploads: 0 };
    let image = st.gpu.clone().and_then(|rs| {
        upload_model(st, &rs, data);
        st.model_view.render(&rs, frame)
    });
    match image {
        Some(id) => egui::Image::new((id, r.rect.size())).paint_at(ui, r.rect),
        None => no_image(ui, r.rect, theme),
    }
    ui.painter().rect_stroke(r.rect, 0, egui::Stroke::new(1.0, theme.border.c()), egui::StrokeKind::Inside);
    axes(ui.painter(), r.rect, &st.camera);
    if !st.selection.items().is_empty() {
        let n = st.selection.items().len();
        let text = match st.selection.single() {
            Some(i) => format!("{} {i}", element_name(st.selection.element)),
            None => t!("{} selected", thousands(n)),
        };
        ui.painter().text(r.rect.left_top() + vec2(8.0, 6.0), egui::Align2::LEFT_TOP, text, egui::TextStyle::Small.resolve(ui.style()), theme.text.c());
    }
}

/// Auswahl in beiden Ansichten: (was, Farbe, Deckkraft).
fn selection_draws(ppp: f32) -> impl Iterator<Item = (What, Color32, f32)> {
    [
        (What::SelectedTriangles, SELECTION_COLOR, 0.55),
        (What::Segments(Segments::Selection), SELECTION_COLOR, 1.0),
        (What::SelectedPoints { size: POINT_BORDER * ppp }, Color32::BLACK, 1.0),
        (What::SelectedPoints { size: POINT * ppp }, SELECTION_COLOR, 1.0),
    ]
    .into_iter()
}

/// Gezeigte Subsets; `None` = Mesh ohne Subsets.
fn shown(subset: Option<usize>, data: &MeshData) -> Vec<Option<usize>> {
    match subset {
        Some(s) => vec![Some(s)],
        None if data.subsets() == 0 => vec![None],
        None => (0..data.subsets()).map(Some).collect(),
    }
}

fn edge_draws<'a>(data: &'a MeshData, subsets: &'a [Option<usize>], color: impl Fn(usize) -> [f32; 4] + 'a) -> impl Iterator<Item = Draw> + 'a {
    subsets.iter().flatten().map(move |&s| {
        let r = &data.edge_ranges[s];
        Draw::new(What::Edges { first: r.start, count: r.len() as u32 }, color(s))
    })
}

fn no_image(ui: &egui::Ui, rect: egui::Rect, theme: &Theme) {
    ui.painter().rect_filled(rect, 0, theme.bg_input.c());
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t!("No 3D display available"), egui::TextStyle::Body.resolve(ui.style()), theme.text_weak.c());
}

/// Achsenkreuz unten links.
fn axes(p: &egui::Painter, rect: egui::Rect, camera: &Orbit) {
    let origin = pos2(rect.left() + 30.0, rect.bottom() - 30.0);
    let turned = Orbit { target: Vec3::ZERO, distance: 10.0, ..*camera };
    let view_proj = turned.view_proj(Vec2::ONE);
    let mut lines: Vec<_> = [(Vec3::X, "X", Color32::from_rgb(230, 90, 90)), (Vec3::Y, "Y", Color32::from_rgb(110, 200, 100)), (Vec3::Z, "Z", Color32::from_rgb(100, 150, 240))]
        .into_iter()
        .map(|(axis, name, color)| {
            let c = view_proj * axis.extend(1.0);
            (vec2(c.x, -c.y) / c.w * 95.0, c.w, name, color)
        })
        .collect();
    lines.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (d, _, name, color) in lines {
        p.line_segment([origin, origin + d], egui::Stroke::new(1.5, color));
        p.text(origin + d * 1.25, egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(10.0), color);
    }
}

/// Geänderte Daten der 3D-Ansicht hochladen.
fn upload_model(st: &mut MeshViewerState, rs: &RenderState, data: &MeshData) {
    let v = &mut st.model_view;
    let device = &rs.device;
    let view = v.mesh.get_or_insert_with(|| MeshView::new(device));
    if v.loaded != Some((st.generation, 0)) {
        view.set_mesh(device, &data.positions, &data.normals, &data.drawable_indices(), &data.edges);
        (v.loaded, v.colors, v.normals, v.tangents, v.selection) = (Some((st.generation, 0)), None, false, false, u64::MAX);
        v.uploads += 1;
    }
    if v.colors != Some(st.shading) {
        if let Some(colors) = st.shading.vertex_colors(data) {
            view.set_colors(device, &colors);
        }
        v.colors = Some(st.shading);
        v.uploads += 1;
    }
    let length = data.stroke_length();
    let strokes = |directions: &[[f32; 3]]| -> Vec<[f32; 3]> {
        data.positions.iter().zip(directions).flat_map(|(p, d)| [*p, (Vec3::from(*p) + Vec3::from(*d).normalize_or_zero() * length).to_array()]).collect()
    };
    if st.normals && !v.normals {
        view.set_segments(device, Segments::Normals, &strokes(&data.normals));
        v.normals = true;
        v.uploads += 1;
    }
    if let Some(t) = data.mesh.tangents.as_ref().filter(|_| st.tangents && !v.tangents) {
        let t: Vec<[f32; 3]> = t.iter().map(|t| [t[0], t[1], t[2]]).collect();
        view.set_segments(device, Segments::Tangents, &strokes(&scene::mesh_info::assembled_directions(&data.mesh, &data.cx.palette, &t)));
        v.tangents = true;
        v.uploads += 1;
    }
    if v.selection != st.selection_stamp {
        upload_selection(view, device, data, &st.selection, &data.positions);
        v.selection = st.selection_stamp;
        v.uploads += 1;
    }
}

/// Auswahl als Flächen, Umrisse und Punkte; `positions` im Raum der Ansicht.
fn upload_selection(view: &mut MeshView, device: &wgpu::Device, data: &MeshData, selection: &Selection, positions: &[[f32; 3]]) {
    let items = selection.items();
    let (mut triangles, mut outlines, mut points) = (Vec::new(), Vec::new(), Vec::new());
    match selection.element {
        Element::Vertex => points.extend(items.iter().filter_map(|&v| positions.get(v as usize).copied())),
        Element::Triangle => {
            for &t in items {
                let Some([a, b, c]) = data.triangle(t, positions) else { continue };
                triangles.extend(data.corners(t));
                if items.len() <= MAX_OUTLINES {
                    outlines.extend([a, b, b, c, c, a]);
                }
                // ohne Fläche wären sie sonst nicht zu sehen
                if data.is_degenerate(t) {
                    points.extend([a, b, c]);
                }
            }
        }
    }
    view.set_selection(device, &triangles, &points);
    view.set_segments(device, Segments::Selection, &outlines);
}

fn uv(ui: &mut egui::Ui, st: &mut MeshViewerState, map: &MapDocument, data: &Arc<MeshData>, theme: &Theme) {
    let mut fit = std::mem::take(&mut st.fit_uv);
    let textures = st.textures(map, data);
    let current = st.texture.as_ref().and_then(|t| textures.iter().find(|(slot, _)| slot == t)).cloned();
    let set = st.uv_set;
    header(ui, &mut fit, |ui| {
        ui.add_enabled_ui(data.info.uv_sets.len() > 1, |ui| {
            egui::ComboBox::from_id_salt("mesh-uv-set").width(56.0).selected_text(format!("UV{}", st.uv_set + 1)).show_ui(ui, |ui| {
                for u in &data.info.uv_sets {
                    ui.selectable_value(&mut st.uv_set, u.index, format!("UV{}", u.index + 1));
                }
            });
        });
        ui.add_enabled_ui(!textures.is_empty(), |ui| {
            let text = current.as_ref().map_or(t!("Without texture"), |c| &c.0);
            let r = egui::ComboBox::from_id_salt("mesh-uv-texture").width(130.0).selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut st.texture, None, t!("Without texture"));
                for (slot, path) in &textures {
                    ui.selectable_value(&mut st.texture, Some(slot.clone()), slot).on_hover_text(path.display().to_string());
                }
            });
            r.response.on_hover_text(t!("Texture of the material behind the UVs (of the shown subset, otherwise of the first one with textures)"));
        });
    });
    let (r, size, pixels) = canvas(ui);
    let painter = ui.painter().with_clip_rect(r.rect);
    painter.rect_filled(r.rect, 0, theme.bg_input.c());
    let Some(coordinates) = data.uvs(st.uv_set) else {
        painter.text(r.rect.center(), egui::Align2::CENTER_CENTER, t!("The mesh has no UVs"), egui::TextStyle::Body.resolve(ui.style()), theme.text_weak.c());
        return;
    };
    fit |= r.double_clicked() || st.uv_set != set;
    if fit {
        // ohne Auswahl das ganze Feld 0–1 und alles, was darüber hinausgeht
        let selected = data.uv_bounds_of(st.uv_set, st.selection.element, st.selection.items()).map(|(lo, hi)| (lo - 0.05, hi + 0.05));
        let all = data.info.uv_sets.iter().find(|u| u.index == st.uv_set).map(|u| (Vec2::from(u.min).min(Vec2::ZERO), Vec2::from(u.max).max(Vec2::ONE)));
        st.uv.fit(selected.or(all).unwrap_or((Vec2::ZERO, Vec2::ONE)), size);
    }
    if r.dragged() {
        st.uv.pan(Vec2::new(r.drag_delta().x, r.drag_delta().y));
    }
    if let Some((scroll, mouse)) = scroll_over(ui, &r) {
        st.uv.zoom(scroll, size, mouse);
    }
    if let Some(p) = r.interact_pointer_pos().filter(|_| r.clicked() && !r.double_clicked()) {
        let hit = data.pick_uv(st.uv_set, st.subset, st.selection.element, &st.uv, size, local(&r, p), st.selection.single());
        st.click(hit, ui.input(|i| i.modifiers), true);
    }
    let at = |uv: Vec2| {
        let p = st.uv.to_screen(size, uv);
        r.rect.min + vec2(p.x, p.y)
    };
    let texture = current.map(|(_, path)| st.images.get(ui.ctx(), &path, |p| {
        let (w, h, mut px) = render::assets::load_rgba(p, TEXTURE_SIZE).ok()?;
        px.chunks_exact_mut(4).for_each(|c| c[3] = 255);
        Some((w, h, px))
    }));
    if let Some(Thumb::Ready(id)) = texture {
        // Zeile 0 der Textur liegt bei V = 1
        let corner = |p: Vec2| {
            let uv = st.uv.to_uv(size, p);
            pos2(uv.x, 1.0 - uv.y)
        };
        painter.image(id, r.rect, egui::Rect::from_min_max(corner(Vec2::ZERO), corner(size)), Color32::from_gray(190));
    }
    grid(&painter, r.rect, size, &st.uv, theme);

    let subsets = shown(st.subset, data);
    let textured = matches!(texture, Some(Thumb::Ready(_)));
    let mut draws = Vec::new();
    for &s in subsets.iter().filter(|_| !textured) {
        let range = data.index_range(s);
        let what = What::Fill { first: range.start, count: range.len() as u32 };
        draws.push(Draw { through: true, ..Draw::new(what, rgba(subset_color(s.unwrap_or(0)), 0.22)) });
    }
    draws.extend(edge_draws(data, &subsets, |s| rgba(subset_color(s), 0.9)).map(|d| Draw { through: true, ..d }));
    let ppp = ui.ctx().pixels_per_point();
    draws.extend(selection_draws(ppp).map(|(what, color, alpha)| Draw { through: true, ..Draw::new(what, rgba(color, alpha)) }));
    let frame = Frame { size: pixels, view_proj: st.uv.view_proj(size), eye: Vec3::ZERO, clear: [0.0; 4], draws, uploads: 0 };
    let image = st.gpu.clone().and_then(|rs| {
        let v = &mut st.uv_image;
        let view = v.mesh.get_or_insert_with(|| MeshView::new(&rs.device));
        if v.loaded != Some((st.generation, st.uv_set)) || v.selection != st.selection_stamp {
            let positions: Vec<[f32; 3]> = coordinates.iter().map(|u| [u[0], u[1], 0.0]).collect();
            if v.loaded != Some((st.generation, st.uv_set)) {
                view.set_mesh(&rs.device, &positions, &data.normals, &data.drawable_indices(), &data.edges);
                v.loaded = Some((st.generation, st.uv_set));
            }
            upload_selection(view, &rs.device, data, &st.selection, &positions);
            v.selection = st.selection_stamp;
            v.uploads += 1;
        }
        v.render(&rs, frame)
    });
    if let Some(id) = image {
        egui::Image::new((id, r.rect.size())).paint_at(ui, r.rect);
    }
    if texture == Some(Thumb::Missing) {
        painter.text(r.rect.left_top() + vec2(8.0, 6.0), egui::Align2::LEFT_TOP, t!("Texture not readable"), egui::TextStyle::Small.resolve(ui.style()), theme.warn.c());
    }
    painter.rect_stroke(r.rect, 0, egui::Stroke::new(1.0, theme.border.c()), egui::StrokeKind::Inside);
    if let Some(p) = r.hover_pos() {
        let uv = st.uv.to_uv(size, local(&r, p));
        painter.text(r.rect.left_bottom() + vec2(8.0, -6.0), egui::Align2::LEFT_BOTTOM, format!("U {:.4}  V {:.4}", uv.x, uv.y), egui::TextStyle::Small.resolve(ui.style()), theme.text.c());
    }
    // Feld 0–1 über allem
    let unit = egui::Rect::from_two_pos(at(Vec2::ZERO), at(Vec2::ONE));
    painter.rect_stroke(unit, 0, egui::Stroke::new(1.5, theme.text.c().gamma_multiply(0.7)), egui::StrokeKind::Middle);
}

/// Linien an den ganzen UV-Einheiten, solange sie nicht zu dicht liegen.
fn grid(p: &egui::Painter, rect: egui::Rect, size: Vec2, view: &UvView, theme: &Theme) {
    if view.scale < 12.0 {
        return;
    }
    let (a, b) = (view.to_uv(size, Vec2::new(0.0, size.y)), view.to_uv(size, Vec2::new(size.x, 0.0)));
    let stroke = egui::Stroke::new(1.0, theme.border.c());
    for u in a.x.ceil() as i64..=b.x.floor() as i64 {
        p.vline(rect.left() + view.to_screen(size, Vec2::new(u as f32, 0.0)).x, rect.y_range(), stroke);
    }
    for v in a.y.ceil() as i64..=b.y.floor() as i64 {
        p.hline(rect.x_range(), rect.top() + view.to_screen(size, Vec2::new(0.0, v as f32)).y, stroke);
    }
}

// ------------------------------------------------------------------ Tabelle

/// Zeilen der Tabelle, ohne sie aufzuzählen.
enum Rows<'a> {
    Range(Range<u32>),
    List(&'a [u32]),
}

impl Rows<'_> {
    fn len(&self) -> usize {
        match self {
            Rows::Range(r) => r.len(),
            Rows::List(l) => l.len(),
        }
    }

    fn get(&self, row: usize) -> u32 {
        match self {
            Rows::Range(r) => r.start + row as u32,
            Rows::List(l) => l[row],
        }
    }

    /// Zeile des Elements oder des nächsten danach.
    fn position(&self, item: u32) -> usize {
        match self {
            Rows::Range(r) => item.clamp(r.start, r.end) as usize - r.start as usize,
            Rows::List(l) => l.partition_point(|&i| i < item),
        }
    }
}

/// Spalten: (Titel, Breite in Zeichen).
fn columns(element: Element, data: &MeshData) -> Vec<(String, usize)> {
    let mut c: Vec<(String, usize)> = vec![("Nr.".into(), 8)];
    let mut add = |on: bool, title: &str, width| {
        if on {
            c.push((title.into(), width));
        }
    };
    match element {
        Element::Vertex => {
            let i = &data.info;
            add(true, t!("Position X, Y, Z (m)"), 33);
            add(i.normals, t!("Normal##vector"), 24);
            add(i.tangents, t!("Tangent, sign"), 28);
            for u in &i.uv_sets {
                add(true, &format!("UV{}", u.index + 1), 20);
            }
            add(i.vertex_colors, t!("Vertex Color R, G, B, A"), 26);
            add(i.skin != "none", if i.skin == "weighted" { t!("Bones (weight)") } else { t!("Bone") }, if i.skin == "weighted" { 40 } else { 6 });
            add(i.generic, t!("Generic"), 10);
        }
        Element::Triangle => {
            add(true, "Vertices", 28);
            add(true, t!("Area (m²)"), 14);
            add(true, t!("Subset"), 7);
            add(true, "Material", 40);
        }
    }
    c
}

fn numbers_text(values: &[f32], width: usize, digits: usize) -> String {
    values.iter().map(|v| format!("{v:>width$.digits$}")).collect::<Vec<_>>().join(" ")
}

/// Zellen einer Zeile, passend zu [`columns`].
fn cells(element: Element, data: &MeshData, i: u32) -> Vec<String> {
    let mut c = vec![i.to_string()];
    let k = i as usize;
    match element {
        Element::Vertex => {
            let m = &data.mesh;
            c.push(numbers_text(&m.positions[k], 10, 4));
            c.extend(m.normals.as_ref().map(|n| numbers_text(&n[k], 7, 3)));
            c.extend(m.tangents.as_ref().map(|t| format!("{} {:>3}", numbers_text(&t[k][..3], 7, 3), t[k][3])));
            c.extend(m.uvs.iter().flatten().map(|uv| numbers_text(&uv[k], 9, 4)));
            c.extend(m.colors.as_ref().map(|v| numbers_text(&v[k], 5, 3)));
            c.extend(m.skin.as_ref().map(|s| match s {
                shapes::Skin::SingleBlend(b) => b[k].to_string(),
                shapes::Skin::Weighted { weights, bone_indices } => {
                    let used = weights[k].iter().zip(bone_indices[k]).filter(|(w, _)| **w > 0.0);
                    used.map(|(w, b)| format!("{b} ({w:.2})")).collect::<Vec<_>>().join(", ")
                }
            }));
            c.extend(m.generic.as_ref().map(|g| format!("{:.4}", g[k])));
        }
        Element::Triangle => {
            let [x, y, z] = data.corners(i);
            c.push(format!("{x:>8} {y:>8} {z:>8}"));
            c.push(data.area(i).map_or(t!("invalid").into(), |a| format!("{a:>12.6}")));
            let subset = data.subset_of_triangle(i);
            c.push(subset.map_or("–".into(), |s| s.to_string()));
            c.push(subset.map_or(String::new(), |s| data.info.subsets[s].material.name.clone()));
        }
    }
    c
}

fn table(ui: &mut egui::Ui, st: &mut MeshViewerState, data: &MeshData, theme: &Theme) {
    ui.horizontal(|ui| {
        let mut element = st.selection.element;
        ui.selectable_value(&mut element, Element::Vertex, t!("Vertices ({})", thousands(data.info.vertices)));
        ui.selectable_value(&mut element, Element::Triangle, t!("Triangles ({})", thousands(data.info.triangles)));
        if element != st.selection.element {
            st.select(element, Vec::new());
        }
        ui.separator();
        ui.checkbox(&mut st.only_selected, t!("Selection only")).on_hover_text(t!("Limit the table to the selected rows"));
        if let Some(s) = st.subset.filter(|_| !st.only_selected) {
            ui.label(RichText::new(t!("only subset {s}")).weak());
        }
        let n = st.selection.items().len();
        if n > 0 {
            ui.label(RichText::new(t!("{} selected", thousands(n))).weak());
            if ui.button(t!("Clear##filter")).clicked() {
                st.click(None, Default::default(), false);
            }
        }
    });
    let element = st.selection.element;
    let font = egui::FontId::monospace(egui::TextStyle::Small.resolve(ui.style()).size);
    let char_width = ui.painter().layout_no_wrap("0".into(), font.clone(), Color32::WHITE).size().x;
    let row_height = (font.size * 1.6).round();
    let columns = columns(element, data);
    // linke Kanten der Spalten, zuletzt die Gesamtbreite
    let mut lefts = vec![6.0];
    lefts.extend(columns.iter().scan(6.0, |x, c| {
        *x += (c.1 as f32 + 2.0) * char_width;
        Some(*x)
    }));
    let width = lefts[columns.len()].max(ui.available_width());
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_height + 2.0), egui::Sense::hover());

    let mut clicked = None;
    let rows = if st.only_selected { Rows::List(st.selection.items()) } else { Rows::Range(data.range(element, st.subset)) };
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = egui::ScrollArea::both().id_salt(("mesh-table", element == Element::Vertex)).auto_shrink([false, false]);
    if std::mem::take(&mut st.reveal) {
        if let Some(&first) = st.selection.items().first() {
            let visible = (ui.available_height() / row_height).max(1.0);
            area = area.vertical_scroll_offset(((rows.position(first) as f32 - visible * 0.3) * row_height).max(0.0));
        }
    }
    let out = area.show_rows(ui, row_height, rows.len(), |ui, visible| {
        for row in visible {
            let item = rows.get(row);
            let (rect, r) = ui.allocate_exact_size(vec2(width, row_height), egui::Sense::click());
            let selected = st.selection.contains(item);
            let fill = if selected {
                Some(theme.selection_fill(theme.bg_panel))
            } else if r.hovered() {
                Some(theme.widget_hover.c().gamma_multiply(0.6))
            } else {
                (row % 2 == 1).then(|| theme.bg_input.c().gamma_multiply(0.35))
            };
            if let Some(fill) = fill {
                ui.painter().rect_filled(rect, 0, fill);
            }
            for (k, (text, x)) in cells(element, data, item).into_iter().zip(&lefts).enumerate() {
                let color = if k == 0 { theme.text_weak.c() } else { theme.text.c() };
                let limit = columns[k].1;
                let text = if text.chars().count() > limit + 1 { text.chars().take(limit).chain(['…']).collect() } else { text };
                ui.painter().text(pos2(rect.left() + x, rect.center().y), egui::Align2::LEFT_CENTER, text, font.clone(), color);
            }
            if r.clicked() {
                clicked = Some(item);
            }
        }
    });
    let p = ui.painter().with_clip_rect(head);
    for (c, x) in columns.iter().zip(&lefts) {
        p.text(pos2(head.left() + x - out.state.offset.x, head.center().y), egui::Align2::LEFT_CENTER, &c.0, font.clone(), theme.text_weak.c());
    }
    p.hline(head.x_range(), head.bottom(), egui::Stroke::new(1.0, theme.border.c()));
    if clicked.is_some() {
        st.click(clicked, ui.input(|i| i.modifiers), false);
    }
}

#[cfg(test)]
#[path = "mesh_viewer_tests.rs"]
mod tests;
