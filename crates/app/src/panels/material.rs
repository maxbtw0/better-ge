//! Material-Fenster: Standard-Material der ausgewählten Shape wie im GE-Material-Editor
//! (Diffuse Map/Farbe, Gloss Map, Glätte, Metalligkeit, Normal Map, Bump Tiefe, Emissive Map,
//! Alpha Blending, Shading Rate) und Abschnitt „Benutzerdefinierter Shader“ (Shader-XML: Variante, Parameter mit
//! Default/Override, Custom-Maps). Alle Änderungen laufen über Commands.
//! Attribut-Zuordnung: `docs/format/i3d-scene.md` (Abschnitt „Materialien“).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::math::fmt_g;
use scene::{Command, MapDocument, Material, NodeId};

use crate::panels::attributes::commit_edit;
use crate::textures::{ShaderCache, TexState, TextureManager, DEFAULT_SPECULAR};
use crate::theme::Theme;

/// Standard-Diffuse-Farbe, wenn eine Diffuse Map entfernt wird (GE schreibt meist `0.5 0.5 0.5 1`).
pub const DEFAULT_DIFFUSE_COLOR: &str = "0.5 0.5 0.5 1";
/// Shading Rates (GE-Auswahl; `1x1` = Attribut fehlt).
pub const SHADING_RATES: [&str; 7] = ["1x1", "1x2", "2x1", "2x2", "2x4", "4x2", "4x4"];

#[derive(Default)]
pub struct MaterialState {
    /// Gewähltes Subset (Index in `materialIds`).
    subset: usize,
    last_node: Option<NodeId>,
    thumbs: HashMap<(PathBuf, bool), egui::TextureHandle>,
    /// Shader-XMLs (eigener Cache, unabhängig von der GPU).
    shaders: ShaderCache,
}

impl MaterialState {
    /// Nach dem Laden einer anderen Map.
    pub fn reset(&mut self) {
        *self = Self::default();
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

/// Befehle zum Zuweisen/Entfernen einer Textur inkl. der GE-Exklusivität: `diffuseColor` nur ohne Diffuse Map,
/// `specularColor` nur ohne Gloss Map (an allen Basegame-i3ds beobachtet).
pub fn texture_commands(m: &Material, slot: &str, filename: Option<String>) -> Vec<Command> {
    let node = m.node;
    let assign = filename.is_some();
    let mut cmds = vec![Command::SetMaterialTexture { material: node, slot: slot.into(), filename }];
    match (slot, assign) {
        ("Texture", true) if m.diffuse_color.is_some() => {
            cmds.push(Command::SetAttribute { node, name: "diffuseColor".into(), value: None });
        }
        ("Texture", false) if m.diffuse_color.is_none() => {
            cmds.push(Command::SetAttribute { node, name: "diffuseColor".into(), value: Some(DEFAULT_DIFFUSE_COLOR.into()) });
        }
        ("Glossmap", true) if m.specular_color.is_some() => {
            cmds.push(Command::SetAttribute { node, name: "specularColor".into(), value: None });
        }
        ("Glossmap", false) if m.specular_color.is_none() => {
            cmds.push(Command::SetAttribute { node, name: "specularColor".into(), value: Some(fmt_floats(&DEFAULT_SPECULAR)) });
        }
        _ => {}
    }
    cmds
}

pub fn fmt_floats(v: &[f32]) -> String {
    v.iter().map(|&f| fmt_g(f)).collect::<Vec<_>>().join(" ")
}

pub fn ui(ui: &mut egui::Ui, st: &mut MaterialState, map: Option<&mut MapDocument>, textures: Option<&TextureManager>, theme: &Theme) {
    let weak = theme.text_weak.c();
    let Some(map) = map else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine I3D geladen").color(weak));
        return;
    };
    let shape = map.selection.primary().filter(|&n| map.is_node(n)).and_then(|n| map.render_instance(n).map(|r| (n, r.material_ids)));
    let Some((node, ids)) = shape.filter(|(_, ids)| !ids.is_empty()) else {
        ui.add_space(8.0);
        ui.label(RichText::new("Keine Shape mit Material ausgewählt").color(weak));
        return;
    };
    if st.last_node != Some(node) {
        st.last_node = Some(node);
        st.subset = 0;
    }
    st.subset = st.subset.min(ids.len() - 1);

    egui::ScrollArea::vertical().id_salt("material").auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::PALETTE).size(theme.font_size + 4.0));
            ui.label(RichText::new(map.name(node)).strong().size(theme.font_size + 2.0));
        });
        if ids.len() > 1 {
            let label = |i: usize| format!("Subset {i}: {}", map.material(ids[i]).map_or("?".into(), |m| m.name.clone()));
            egui::ComboBox::from_id_salt("material-subset").selected_text(label(st.subset)).width(260.0).show_ui(ui, |ui| {
                for i in 0..ids.len() {
                    ui.selectable_value(&mut st.subset, i, label(i));
                }
            });
        }
        let Some(m) = map.material(ids[st.subset]).cloned() else {
            ui.label(RichText::new(format!("materialId {} nicht gefunden", ids[st.subset])).color(theme.error.c()));
            return;
        };
        ui.add_space(4.0);
        material_grid(ui, st, map, &m, textures, theme);
        if m.custom_shader_file.is_some() {
            ui.add_space(8.0);
            custom_shader_ui(ui, st, map, &m, textures, theme);
        }
    });
}

fn material_grid(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, m: &Material, textures: Option<&TextureManager>, theme: &Theme) {
    let weak = theme.text_weak.c();
    let node = m.node;
    let row_w = (ui.available_width() - 130.0).max(120.0);
    egui::Grid::new(("material-grid", node)).num_columns(2).spacing([12.0, 6.0]).striped(false).show(ui, |ui| {
        ui.label("Name");
        if let Some(v) = commit_edit(ui, ui.id().with(("mat-name", node)), &m.name, row_w) {
            run(map.execute(Command::SetAttribute { node, name: "name".into(), value: Some(v) }));
        }
        ui.end_row();
        ui.label("materialId");
        ui.label(RichText::new(m.material_id.to_string()).monospace());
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
                                edit_in_transaction(map, "Diffuse Color", Command::SetAttribute { node, name: "diffuseColor".into(), value: Some(fmt_floats(&v)) });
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
                    for (i, name) in [(0usize, "Glätte"), (2, "Metalligkeit")] {
                        ui.label(name);
                        ui.horizontal(|ui| {
                            let mut v = spec[i];
                            let r = ui.add_enabled(enabled, egui::Slider::new(&mut v, 0.0..=1.0).max_decimals(4));
                            if r.changed() {
                                let mut s = spec;
                                s[i] = v;
                                edit_in_transaction(map, name, Command::SetAttribute { node, name: "specularColor".into(), value: Some(fmt_floats(&s)) });
                            }
                            if !enabled {
                                ui.label(RichText::new("(aus Gloss Map)").color(weak));
                            } else if m.specular_color.is_none() {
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
                            edit_in_transaction(map, "Bump Tiefe", Command::SetAttribute { node: nm, name: "bumpDepth".into(), value });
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
            run(map.execute(Command::SetAttribute { node, name: "alphaBlending".into(), value: ab.then(|| "true".into()) }));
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
                    run(map.execute(Command::SetAttribute { node, name: "shadingRate".into(), value }));
                }
            }
        });
        ui.end_row();

        if m.custom_shader_file.is_none() {
            ui.label("Custom Shader");
            ui.label(RichText::new("–").color(weak));
            ui.end_row();
        }
    });
}

/// Abschnitt „Benutzerdefinierter Shader“: Shader-Datei, Variante (Auswahl aus der XML), Parameter mit Default bzw.
/// Override (`<CustomParameter>`), Custom-Maps (`<Custommap>` bzw. Default-Datei der XML).
fn custom_shader_ui(ui: &mut egui::Ui, st: &mut MaterialState, map: &mut MapDocument, m: &Material, textures: Option<&TextureManager>, theme: &Theme) {
    let weak = theme.text_weak.c();
    let node = m.node;
    let ms = {
        let file = |fid: u32| map.file(fid).map(|f| (f.filename.clone(), f.path.clone()));
        st.shaders.material_shader(m, &file)
    };
    egui::CollapsingHeader::new(RichText::new("Benutzerdefinierter Shader").strong()).id_salt(("custom-shader", node)).default_open(true).show(ui, |ui| {
        let Some(ms) = ms else {
            ui.label(RichText::new(format!("Shader-Datei (fileId {}) fehlt in <Files>", m.custom_shader_file.unwrap_or(0))).color(theme.error.c()));
            return;
        };
        let row_w = (ui.available_width() - 130.0).max(120.0);
        egui::Grid::new(("custom-shader-grid", node)).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Shader-Datei");
            ui.add(egui::Label::new(RichText::new(&ms.filename).monospace()).truncate()).on_hover_text(ms.path.display().to_string());
            ui.end_row();
            ui.label("Darstellung");
            ui.label(RichText::new(ms.family.label()).color(weak));
            ui.end_row();
            let Some(xml) = &ms.xml else {
                ui.label("");
                ui.label(RichText::new("Shader-XML nicht lesbar (siehe Konsole)").color(theme.error.c()));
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
                run(map.execute(Command::SetAttribute { node, name: "customShaderVariation".into(), value: pick }));
            }
            ui.end_row();
            if let Some(r) = &ms.resolved {
                ui.label("Defines");
                let defs = if r.config_defines.is_empty() { "–".to_string() } else { r.config_defines.join(" ") };
                ui.add(egui::Label::new(RichText::new(defs).monospace().small().color(weak)).wrap());
                ui.end_row();
            }
        });
        let Some(r) = &ms.resolved else { return };
        let xml = ms.xml.as_ref().expect("resolved ⇒ xml");

        ui.add_space(6.0);
        ui.label(RichText::new(format!("Parameter ({})", r.parameters.len())).strong());
        egui::Grid::new(("custom-shader-params", node)).num_columns(3).spacing([8.0, 4.0]).striped(true).show(ui, |ui| {
            for p in &r.parameters {
                let overridden = p.override_value.is_some();
                let name = RichText::new(&p.name).monospace();
                let name = if overridden { name.strong() } else { name.color(weak) };
                let mut hover = format!("{} · Gruppe {}\nDefault: {}", p.kind.name(), p.group, p.default_value.as_deref().unwrap_or("–"));
                if let Some(d) = &p.description {
                    hover = format!("{}\n\n{hover}", d.replace("\\n", "\n"));
                }
                ui.label(name).on_hover_text(hover);
                let array = xml.parameter(&p.name).and_then(|x| x.array_size);
                if let Some(n) = array {
                    ui.label(RichText::new(format!("Array [{n}] (nur Anzeige)")).color(weak));
                } else {
                    let comps = p.kind.components().clamp(1, 4);
                    let mut v = p.value;
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        for c in v.iter_mut().take(comps) {
                            changed |= ui.add(egui::DragValue::new(c).speed(0.01).max_decimals(4)).changed();
                        }
                    });
                    if changed {
                        let value = fmt_floats(&v[..comps]);
                        edit_in_transaction(map, &format!("Shader-Parameter {}", p.name), Command::SetCustomParameter { material: node, name: p.name.clone(), value: Some(value) });
                    }
                }
                if overridden {
                    if ui.small_button(icons::ARROW_COUNTER_CLOCKWISE).on_hover_text("Auf Default der Shader-XML zurücksetzen").clicked() {
                        run(map.execute(Command::SetCustomParameter { material: node, name: p.name.clone(), value: None }));
                    }
                } else {
                    ui.label(RichText::new("Default").small().color(weak));
                }
                ui.end_row();
            }
        });
        if !r.unknown_parameters.is_empty() {
            ui.label(RichText::new(format!("Ohne Entsprechung in der XML/Variante: {}", r.unknown_parameters.join(", "))).color(theme.warn.c()).small());
        }

        ui.add_space(6.0);
        ui.label(RichText::new(format!("Custom-Maps ({})", r.maps.len())).strong());
        egui::Grid::new(("custom-shader-maps", node)).num_columns(2).spacing([8.0, 4.0]).striped(true).show(ui, |ui| {
            for cm in &r.maps {
                ui.label(RichText::new(&cm.name).monospace()).on_hover_text(format!("Gruppe {}{}", cm.group, if cm.srgb { ", sRGB" } else { ", linear" }));
                let (text, path) = match (cm.file_id.and_then(|f| map.file(f)), &cm.default_filename) {
                    (Some(f), _) => (RichText::new(&f.filename).monospace(), Some(f.path.clone())),
                    (None, _) if cm.file_id.is_some() => (RichText::new("Dateiverweis fehlt").color(theme.error.c()), None),
                    (None, Some(d)) => (RichText::new(format!("(Standard) {d}")).monospace().color(weak), Some(map.resolve_path(d))),
                    (None, None) => (RichText::new("–").color(weak), None),
                };
                ui.horizontal(|ui| {
                    if ms.family == render::ShaderFamily::SnowHeap {
                        if ui.small_button(format!("{} Datei…", icons::FOLDER_OPEN)).clicked() {
                            if let Some(p) = pick_texture(map, path.as_deref()) {
                                let filename = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                                run(map.execute(Command::SetCustomMap { material: node, name: cm.name.clone(), filename: Some(filename) }));
                            }
                        }
                        if cm.file_id.is_some() && ui.small_button(icons::ARROW_COUNTER_CLOCKWISE).on_hover_text("Auf Standardtextur zurücksetzen").clicked() {
                            run(map.execute(Command::SetCustomMap { material: node, name: cm.name.clone(), filename: None }));
                        }
                    }
                    let r = ui.add(egui::Label::new(text).truncate());
                    if let Some(p) = &path {
                        r.on_hover_text(p.display().to_string());
                        if let Some(TexState::Loaded { info, .. }) = textures.and_then(|t| t.get(p, cm.srgb)) {
                            ui.label(RichText::new(format!("{}×{} {:?}", info.width, info.height, info.format)).small().color(weak));
                        }
                    }
                });
                ui.end_row();
            }
        });
        if !r.unknown_maps.is_empty() {
            ui.label(RichText::new(format!("Custommap ohne Entsprechung: {}", r.unknown_maps.join(", "))).color(theme.warn.c()).small());
        }
    });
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
                        if let Some(p) = pick_texture(map, file.as_ref().map(|f| f.path.as_path())) {
                            let name = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                            let label = format!("{} zuweisen", SLOTS.iter().find(|s| s.0 == slot).map_or(slot, |s| s.1));
                            run(map.execute_all(&label, texture_commands(m, slot, Some(name))));
                        }
                    }
                    if file.is_some() && ui.small_button(icons::X).on_hover_text("Textur entfernen").clicked() {
                        let label = format!("{} entfernen", SLOTS.iter().find(|s| s.0 == slot).map_or(slot, |s| s.1));
                        run(map.execute_all(&label, texture_commands(m, slot, None)));
                    }
                    if let Some(s) = state {
                        let text = match s {
                            TexState::Pending => "lädt…".to_string(),
                            TexState::Loaded { info, .. } => format!(
                                "{}×{} {:?}, {} Mips{}{}",
                                info.width,
                                info.height,
                                info.format,
                                info.mips,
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

fn pick_texture(map: &MapDocument, current: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().add_filter("Textur", &["dds", "png"]).set_title("Textur wählen");
    let dir = current.and_then(Path::parent).filter(|p| p.is_dir()).map(Path::to_path_buf).or_else(|| map.path().and_then(Path::parent).map(Path::to_path_buf));
    if let Some(dir) = dir {
        d = d.set_directory(dir);
    }
    d.pick_file()
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn float_formatting() {
        assert_eq!(fmt_floats(&[0.5, 1.0, 0.25]), "0.5 1 0.25");
    }
}
