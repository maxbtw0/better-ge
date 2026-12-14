//! Fenster „Terrain Brushes“ (Kategorie Map): Pinsel für Höhe, Textur, Foliage, Info-Layer und Meshes.
//! Aufbau angelehnt an das GE-Fenster „Terrain Bearbeitung“ (Abschnitte Pinsel, Modellieren, Rauschen, Erodieren,
//! Textur/Foliage/Info/Mesh). Zustand und Viewport-Werkzeug: [`crate::terrain_brush`].

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::PlaneKind;

use super::OpenMap;
use crate::keybinds::{Command, Keybinds};
use crate::terrain_brush::{foliage_target, BrushPreset, BrushState, BrushTab, ButtonOp, LimitCfg, LimitOptions, NoiseSettings, PenShape};
use crate::theme::Theme;

const LABEL_WIDTH: f32 = 130.0;

fn section(ui: &mut egui::Ui, id: &str, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt(("terrain_brush", id)).default_open(open).show(ui, |ui| {
        ui.add_space(2.0);
        egui::Grid::new(("terrain_brush_grid", id)).num_columns(2).spacing([10.0, 6.0]).show(ui, add);
        ui.add_space(4.0);
    });
}

fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    let r = ui.add_sized([LABEL_WIDTH, ui.spacing().interact_size.y], egui::Label::new(RichText::new(label).weak()).truncate());
    if !hint.is_empty() {
        r.on_hover_text(hint);
    }
    ui.horizontal_wrapped(add);
    ui.end_row();
}

fn slider(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, log: bool) {
    ui.add(egui::Slider::new(v, range).logarithmic(log).clamping(egui::SliderClamping::Never).max_decimals(3));
}

fn combo_str(ui: &mut egui::Ui, id: &str, value: &mut String, empty: &str, items: &[String]) {
    let text = if value.is_empty() { empty.to_string() } else { value.clone() };
    egui::ComboBox::from_id_salt(("terrain_brush_combo", id)).width(200.0).selected_text(text).height(400.0).show_ui(ui, |ui| {
        if !empty.is_empty() {
            ui.selectable_value(value, String::new(), empty);
        }
        for it in items {
            ui.selectable_value(value, it.clone(), it);
        }
    });
}

pub fn ui(ui: &mut egui::Ui, st: &mut BrushState, open: Option<&mut OpenMap>, theme: &Theme, keys: &Keybinds) {
    let before = st.cfg.clone();
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    header(ui, st, o, theme, keys);
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let tab = st.cfg.tab;
        brush_section(ui, st, tab);
        match tab {
            BrushTab::Height => height_sections(ui, st, keys),
            BrushTab::Texture => texture_section(ui, st, o),
            BrushTab::Foliage => foliage_section(ui, st, o),
            BrushTab::Info => info_section(ui, st, o, keys),
            BrushTab::Mesh => mesh_section(ui, st, o, keys),
        }
        if matches!(tab, BrushTab::Height | BrushTab::Texture | BrushTab::Foliage) {
            noise_section(ui, &mut st.cfg.brush_mut(tab).noise);
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "LMT/MMT/RMT malen · Alt halten = Kamera · Strg+Mausrad = Größe · {} = Wert unter dem Pinsel übernehmen · ein Strich = ein Undo-Schritt ({}), {} speichert.",
                keys.text(Command::BrushPick),
                keys.text(Command::Undo),
                keys.text(Command::Save)
            ))
            .weak()
            .small(),
        );
    });
    if st.cfg != before {
        st.changed = true;
    }
}

fn header(ui: &mut egui::Ui, st: &mut BrushState, o: &OpenMap, theme: &Theme, keys: &Keybinds) {
    ui.horizontal_wrapped(|ui| {
        for tab in BrushTab::ALL {
            if ui.selectable_label(st.cfg.tab == tab, tab.label()).clicked() {
                st.cfg.tab = tab;
                st.active = true;
            }
        }
    });
    ui.horizontal(|ui| {
        let (icon, text) = if st.active { (icons::PAINT_BRUSH_BROAD, "Pinsel aktiv") } else { (icons::CURSOR, "Pinsel aus (Auswählen)") };
        if ui.add(egui::Button::selectable(st.active, format!("{icon} {text}"))).on_hover_text("Malmodus im Viewport ein-/ausschalten (auch über die Werkzeugleiste)").clicked() {
            st.active = !st.active;
        }
        if o.terrain.is_none() {
            ui.label(RichText::new("Die Map hat kein Terrain.").color(c(theme.error)));
        } else if st.cfg.tab == BrushTab::Texture && o.map.terrain_weights().is_none() {
            ui.label(RichText::new("Textur-Weights werden noch geladen …").weak());
        }
    });
    if let Some((ok, m)) = &st.message {
        let col = if *ok { c(theme.success) } else { c(theme.warn) };
        ui.label(RichText::new(m).color(col).small());
    }
    let _ = keys;
}

fn c(rgb: crate::theme::Rgb) -> egui::Color32 {
    egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

fn brush_section(ui: &mut egui::Ui, st: &mut BrushState, tab: BrushTab) {
    let presets: Vec<String> = st.cfg.presets.iter().filter(|p| p.tab == tab).map(|p| p.name.clone()).collect();
    let mut load: Option<String> = None;
    let mut save = false;
    let mut delete = false;
    let mut create: Option<String> = None;
    {
        let b = st.cfg.brush_mut(tab);
        section(ui, "brush", "Pinsel", true, |ui| {
            row(ui, "Größe", "Radius in m (Strg+Mausrad im Viewport)", |ui| slider(ui, &mut b.size, 0.25..=200.0, true));
            row(ui, "Voreinstellungen", "Pinsel-Einstellungen dieses Reiters speichern und laden", |ui| {
                let sel = st.preset_sel.clone();
                egui::ComboBox::from_id_salt(("terrain_brush_preset", tab as u8)).width(140.0).selected_text(if presets.contains(&sel) { sel.clone() } else { String::new() }).show_ui(ui, |ui| {
                    for p in &presets {
                        if ui.selectable_label(*p == sel, p).clicked() {
                            load = Some(p.clone());
                        }
                    }
                });
                let has = presets.contains(&sel);
                if ui.add_enabled(has, egui::Button::new(icons::FLOPPY_DISK)).on_hover_text("Gewählte Voreinstellung überschreiben").clicked() {
                    save = true;
                }
                if ui.button(icons::FILE_PLUS).on_hover_text("Neue Voreinstellung").clicked() {
                    st.preset_new = Some(String::new());
                }
                if ui.add_enabled(has, egui::Button::new(icons::X)).on_hover_text("Voreinstellung löschen").clicked() {
                    delete = true;
                }
            });
            if let Some(name) = &mut st.preset_new {
                row(ui, "", "", |ui| {
                    let r = ui.add(egui::TextEdit::singleline(name).hint_text("Name").desired_width(140.0));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button("Anlegen").clicked() || enter) && !name.trim().is_empty() {
                        create = Some(name.trim().to_string());
                    }
                    if ui.button("Abbrechen").clicked() {
                        create = Some(String::new());
                    }
                });
            }
            if tab != BrushTab::Height {
                row(ui, "Deckkraft", "Stärke bzw. Dichte je Abdruck", |ui| slider(ui, &mut b.opacity[0], 0.0..=1.0, false));
            }
            row(ui, "Härte", "Anteil des Radius mit voller Stärke", |ui| slider(ui, &mut b.hardness, 0.0..=1.0, false));
            row(ui, "Pinselart", "", |ui| {
                egui::ComboBox::from_id_salt(("terrain_brush_shape", tab as u8)).selected_text(b.shape.label()).show_ui(ui, |ui| {
                    for s in [PenShape::Round, PenShape::Square] {
                        ui.selectable_value(&mut b.shape, s, s.label());
                    }
                });
            });
            for (k, name) in ["LMT", "MMT", "RMT"].iter().enumerate() {
                row(ui, name, "Operation der linken/mittleren/rechten Maustaste („Kamera“ = Taste navigiert)", |ui| {
                    egui::ComboBox::from_id_salt(("terrain_brush_op", tab as u8, k)).selected_text(b.buttons[k].label()).show_ui(ui, |ui| {
                        for &op in ButtonOp::options(tab) {
                            ui.selectable_value(&mut b.buttons[k], op, op.label());
                        }
                    });
                });
                if tab == BrushTab::Height {
                    row(ui, &format!("Deckkraft {name}"), "", |ui| slider(ui, &mut b.opacity[k], 0.0..=1.0, false));
                }
            }
        });
    }
    if let Some(name) = load {
        if let Some(p) = st.cfg.presets.iter().find(|p| p.tab == tab && p.name == name) {
            *st.cfg.brush_mut(tab) = p.brush.clone();
        }
        st.preset_sel = name;
    }
    if save {
        let b = st.cfg.brush(tab).clone();
        if let Some(p) = st.cfg.presets.iter_mut().find(|p| p.tab == tab && p.name == st.preset_sel) {
            p.brush = b;
        }
    }
    if delete {
        let sel = st.preset_sel.clone();
        st.cfg.presets.retain(|p| !(p.tab == tab && p.name == sel));
        st.preset_sel.clear();
    }
    if let Some(name) = create {
        st.preset_new = None;
        if !name.is_empty() {
            let brush = st.cfg.brush(tab).clone();
            st.cfg.presets.retain(|p| !(p.tab == tab && p.name == name));
            st.cfg.presets.push(BrushPreset { name: name.clone(), tab, brush });
            st.preset_sel = name;
        }
    }
}

fn height_sections(ui: &mut egui::Ui, st: &mut BrushState, keys: &Keybinds) {
    let h = &mut st.cfg.height_opts;
    section(ui, "model", "Modellieren", true, |ui| {
        row(ui, "Ersetzen", "Zielhöhe (Welt-m) für die Operation „Ersetzen“", |ui| {
            ui.add(egui::DragValue::new(&mut h.replace_height).speed(0.1).suffix(" m").max_decimals(2));
        });
        row(ui, "Limit ersetzen", "", |ui| {
            egui::ComboBox::from_id_salt("terrain_brush_limit").selected_text(h.replace_limit.label()).show_ui(ui, |ui| {
                for l in LimitCfg::ALL {
                    ui.selectable_value(&mut h.replace_limit, l, l.label());
                }
            });
        });
        row(ui, "", "", |ui| {
            ui.label(RichText::new(format!("Übernimmt die Höhe unter dem Pinsel: {}", keys.text(Command::BrushPick))).weak().small());
        });
    });
    let e = &mut h.erosion;
    section(ui, "erode", "Erodieren", false, |ui| {
        row(ui, "Regentropfen", "Tropfen pro Sekunde Malen", |ui| {
            ui.add(egui::DragValue::new(&mut e.drops).range(1..=2000));
        });
        row(ui, "Durchläufe", "Schritte je Tropfen", |ui| {
            ui.add(egui::DragValue::new(&mut e.lifetime).range(1..=200));
        });
        row(ui, "Erosionsrate", "", |ui| slider(ui, &mut e.erosion, 0.0..=1.0, false));
        row(ui, "Ablagerungsrate", "", |ui| slider(ui, &mut e.deposition, 0.0..=1.0, false));
        row(ui, "Trägheit", "0 = Wasser folgt sofort dem Gefälle", |ui| slider(ui, &mut e.inertia, 0.0..=0.95, false));
        row(ui, "Verdunstung", "", |ui| slider(ui, &mut e.evaporation, 0.0..=0.5, false));
        row(ui, "", "", |ui| {
            ui.label(RichText::new("Als Operation „Erodieren“ einer Maustaste zuweisen.").weak().small());
        });
    });
}

fn noise_section(ui: &mut egui::Ui, n: &mut NoiseSettings) {
    section(ui, "noise", "Rauschen", false, |ui| {
        row(ui, "Rauschen aktivieren", "Stärke des Pinsels mit fBm-Rauschen modulieren", |ui| {
            ui.checkbox(&mut n.enabled, "");
            ui.checkbox(&mut n.only_add, "Nur Pinseloperation hinzufügen/ersetzen");
        });
        ui.add_enabled_ui(n.enabled, |ui| {
            ui.label(RichText::new("Saat").weak());
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut n.seed));
                if ui.button("Zufällige Saat").clicked() {
                    n.seed = (ui.input(|i| i.time) * 1e6) as u32 ^ 0x5bd1_e995;
                }
            });
            ui.end_row();
        });
        ui.add_enabled_ui(n.enabled, |ui| {
            ui.label(RichText::new("Beständigkeit").weak());
            slider(ui, &mut n.persistence, 0.0..=1.0, false);
            ui.end_row();
        });
        ui.add_enabled_ui(n.enabled, |ui| {
            ui.label(RichText::new("Frequenz").weak()).on_hover_text("1/m – kleiner = größere Flecken");
            slider(ui, &mut n.frequency, 0.001..=4.0, true);
            ui.end_row();
        });
        ui.add_enabled_ui(n.enabled, |ui| {
            ui.label(RichText::new("Octaves").weak());
            ui.add(egui::DragValue::new(&mut n.octaves).range(1..=12));
            ui.end_row();
        });
    });
}

fn texture_names(o: &OpenMap) -> Vec<String> {
    let Some(l) = o.terrain_tex.layers.as_ref() else { return Vec::new() };
    let mut v: Vec<String> = l.combined.iter().map(|c| c.name.clone()).collect();
    let in_combined = |n: &str| l.combined.iter().any(|c| c.layers.iter().any(|x| x == n));
    v.extend(l.layers.iter().filter(|x| !in_combined(&x.name)).map(|x| x.name.clone()));
    v
}

fn foliage_names(o: &OpenMap) -> Vec<String> {
    o.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage).flat_map(|d| d.foliage_types).collect()
}

fn limit_rows(ui: &mut egui::Ui, st: &mut BrushState, o: &OpenMap, which: BrushTab, textures: &[String], foliage: &[String]) {
    let lim: &mut LimitOptions = if which == BrushTab::Texture { &mut st.cfg.texture_opts.limit } else { &mut st.cfg.foliage_opts.limit };
    let mut l = lim.clone();
    row(ui, "Neigungslimit Start", "Nur malen, wo die Neigung (Grad) dazwischen liegt", |ui| {
        ui.add(egui::DragValue::new(&mut l.slope_start).range(0.0..=90.0).suffix("°"));
        ui.label("bis");
        ui.add(egui::DragValue::new(&mut l.slope_end).range(0.0..=90.0).suffix("°"));
    });
    row(ui, "Limit-To aktivieren", "Neigung, Textur- und Foliage-Grenze anwenden", |ui| {
        ui.checkbox(&mut l.enabled, "");
    });
    ui.add_enabled_ui(l.enabled, |ui| {
        ui.label(RichText::new("Auf Textur limitieren").weak());
        combo_str(ui, &format!("limit_tex{}", which as u8), &mut l.texture, "–", textures);
        ui.end_row();
    });
    ui.add_enabled_ui(l.enabled, |ui| {
        ui.label(RichText::new("Grenze zum Foliage").weak());
        combo_str(ui, &format!("limit_fol{}", which as u8), &mut l.foliage, "–", foliage);
        ui.end_row();
    });
    let names = if l.foliage.is_empty() { Vec::new() } else { st.state_names(o, &l.foliage).to_vec() };
    ui.add_enabled_ui(l.enabled && !l.foliage.is_empty(), |ui| {
        ui.label(RichText::new("Grenze zum Foliage State").weak());
        let max = foliage_target(&o.map, &l.foliage).map_or(0, |t| t.max_state());
        let label = |s: u32| if s == 0 { "beliebig".to_string() } else { names.get(s as usize - 1).map_or(format!("{s}"), |n| format!("{s}: {n}")) };
        egui::ComboBox::from_id_salt(("terrain_brush_limit_state", which as u8)).width(200.0).selected_text(label(l.foliage_state)).height(400.0).show_ui(ui, |ui| {
            for s in 0..=max.min(64) {
                ui.selectable_value(&mut l.foliage_state, s, label(s));
            }
        });
        ui.end_row();
    });
    let lim: &mut LimitOptions = if which == BrushTab::Texture { &mut st.cfg.texture_opts.limit } else { &mut st.cfg.foliage_opts.limit };
    *lim = l;
}

fn texture_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap) {
    let textures = texture_names(o);
    let foliage = foliage_names(o);
    section(ui, "texture", "Textur", true, |ui| {
        row(ui, "Textur Layer", "CombinedLayer (Varianten 01/02 werden fleckig gemischt) oder einzelner Layer", |ui| {
            combo_str(ui, "tex_layer", &mut st.cfg.texture_opts.layer, "", &textures);
        });
        limit_rows(ui, st, o, BrushTab::Texture, &textures, &foliage);
    });
}

fn foliage_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap) {
    let textures = texture_names(o);
    let foliage = foliage_names(o);
    section(ui, "foliage", "Foliage", true, |ui| {
        row(ui, "Foliage Ebene", "FoliageType (Strg+R übernimmt Foliage und Zustand unter dem Pinsel)", |ui| {
            combo_str(ui, "fol_type", &mut st.cfg.foliage_opts.foliage, "", &foliage);
        });
        let f = st.cfg.foliage_opts.foliage.clone();
        let target = foliage_target(&o.map, &f);
        let names = if f.is_empty() { Vec::new() } else { st.state_names(o, &f).to_vec() };
        row(ui, "Ebenen Status", "Wachstumszustand (Wert der Zustandsbits)", |ui| {
            let max = target.map_or(0, |t| t.max_state());
            let label = |s: u32| names.get(s as usize - 1).map_or(format!("{s}"), |n| format!("{s}: {n}"));
            let s = &mut st.cfg.foliage_opts.state;
            egui::ComboBox::from_id_salt("terrain_brush_state").width(200.0).selected_text(label((*s).max(1))).height(400.0).show_ui(ui, |ui| {
                for v in 1..=max.clamp(1, 64) {
                    ui.selectable_value(s, v, label(v));
                }
            });
        });
        if let Some(t) = target {
            row(ui, "Foliage Kanäle", "", |ui| {
                ui.label(
                    RichText::new(if t.type_bits > 0 {
                        format!("Typ {} in Kanal 0–{}, Zustand in Kanal {}–{}", t.type_index, t.type_bits - 1, t.type_bits, t.num_channels - 1)
                    } else {
                        format!("Zustand in Kanal 0–{} (eigene Density Map)", t.num_channels - 1)
                    })
                    .weak()
                    .small(),
                );
            });
        }
        limit_rows(ui, st, o, BrushTab::Foliage, &textures, &foliage);
    });
}

fn info_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap, keys: &Keybinds) {
    let defs: Vec<scene::PlaneDef> = o.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Info).collect();
    let i = &mut st.cfg.info_opts;
    section(ui, "info", "Info", true, |ui| {
        row(ui, "Info Ebene", "", |ui| {
            let names: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
            combo_str(ui, "info_layer", &mut i.layer, "", &names);
        });
        let def = defs.iter().find(|d| d.name == i.layer);
        let groups: Vec<String> = def.map(|d| d.groups.iter().map(|g| g.name.clone()).collect()).unwrap_or_default();
        if !groups.is_empty() {
            row(ui, "Gruppe", "Kanalgruppe des Info-Layers (leer = alle Kanäle)", |ui| combo_str(ui, "info_group", &mut i.group, "alle Kanäle", &groups));
        }
        let group = def.and_then(|d| d.group(&i.group)).filter(|_| !i.group.is_empty());
        let bits = group.map_or(def.map_or(8, |d| d.num_channels), |g| g.num_channels).clamp(1, 32);
        let options: Vec<(u32, String)> = group.map(|g| g.options.clone()).unwrap_or_default();
        row(ui, "Wert", "Wert der Kanäle (Strg+R übernimmt den Wert unter dem Pinsel)", |ui| {
            ui.add(egui::DragValue::new(&mut i.value).range(0..=terrain::grid::bit_mask(bits)));
            if !options.is_empty() {
                let cur = options.iter().find(|x| x.0 == i.value).map_or(String::new(), |x| x.1.clone());
                egui::ComboBox::from_id_salt("terrain_brush_info_opt").selected_text(cur).show_ui(ui, |ui| {
                    for (v, n) in &options {
                        ui.selectable_value(&mut i.value, *v, format!("{v} {n}"));
                    }
                });
            }
        });
        row(ui, "Entfernen", "", |ui| {
            ui.checkbox(&mut i.remove_any, "jeden Wert löschen (sonst nur den gewählten)");
        });
        row(ui, "Anzeigen", "Werte rund um den Pinsel im Viewport einfärben (gewählter Wert kräftiger)", |ui| {
            ui.checkbox(&mut i.show, "Info-Layer im Viewport einfärben");
        });
        row(ui, "", "", |ui| {
            ui.label(RichText::new(format!("{} übernimmt den Wert unter dem Pinsel.", keys.text(Command::BrushPick))).weak().small());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jeder Reiter zeichnet ohne Map, mit Map ohne Terrain und nach Klicks auf die Reiter (kein Absturz).
    #[test]
    fn every_tab_renders() {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let keys = Keybinds::default();
        let mut st = BrushState::default();
        let xml = r#"<i3D name="t"><Scene><TransformGroup name="a" nodeId="1"/></Scene></i3D>"#;
        let map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), None, scene::PathConfig::default());
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        let mut o = OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), last_view_ray: None, skin: Default::default() };
        for tab in BrushTab::ALL {
            st.cfg.tab = tab;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| super::ui(ui, &mut st, None, &theme, &keys));
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| super::ui(ui, &mut st, Some(&mut o), &theme, &keys));
        }
        assert!(!st.changed, "nur Zeichnen ändert nichts");
        st.cfg.height.size = 3.0;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| super::ui(ui, &mut st, Some(&mut o), &theme, &keys));
    }
}

fn mesh_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap, keys: &Keybinds) {
    st.mesh_templates.retain(|&n| o.map.is_node(n));
    let templates: Vec<String> = st.mesh_templates.iter().map(|&n| o.map.name(n).to_string()).collect();
    let sel = crate::actions::top_level(&o.map, o.map.selection.nodes());
    let mut take = false;
    let m = &mut st.cfg.mesh_opts;
    section(ui, "mesh", "Mesh", true, |ui| {
        row(ui, "Vorlagen", "Diese Objekte werden zufällig kopiert", |ui| {
            if templates.is_empty() {
                ui.label(RichText::new("keine").weak());
            } else {
                ui.label(templates.join(", "));
            }
        });
        row(ui, "", "", |ui| {
            if ui.add_enabled(!sel.is_empty(), egui::Button::new(format!("{} Aus Auswahl übernehmen", icons::ARROW_FAT_LINE_DOWN))).on_hover_text(format!("auch {} im Viewport", keys.text(Command::BrushPick))).clicked() {
                take = true;
            }
        });
        row(ui, "Zielgruppe", "TransformGroup, unter die gemalt wird (wird beim ersten Strich angelegt); Entfernen löscht nur deren Kinder", |ui| {
            ui.add(egui::TextEdit::singleline(&mut m.target).desired_width(160.0));
        });
        row(ui, "Max. Distanz", "Abstand zu anderen Objekten der Gruppe: je Objekt zufällig zwischen Min. und Max.", |ui| {
            ui.add(egui::DragValue::new(&mut m.max_dist).range(0.0..=1000.0).speed(0.1).suffix(" m"));
        });
        row(ui, "Min. Distanz", "", |ui| {
            ui.add(egui::DragValue::new(&mut m.min_dist).range(0.0..=1000.0).speed(0.1).suffix(" m"));
        });
        row(ui, "Neigungslimit", "Nur zwischen diesen Neigungen (Grad)", |ui| {
            ui.add(egui::DragValue::new(&mut m.slope_start).range(0.0..=90.0).suffix("°"));
            ui.label("bis");
            ui.add(egui::DragValue::new(&mut m.slope_end).range(0.0..=90.0).suffix("°"));
        });
        row(ui, "Skalierung", "Zufällige gleichmäßige Skalierung", |ui| {
            ui.add(egui::DragValue::new(&mut m.scale_min).range(0.01..=100.0).speed(0.01));
            ui.label("bis");
            ui.add(egui::DragValue::new(&mut m.scale_max).range(0.01..=100.0).speed(0.01));
        });
        row(ui, "Am Gelände ausrichten", "", |ui| {
            ui.checkbox(&mut m.align_to_terrain, "");
        });
        row(ui, "Zufällige Y Rotation", "", |ui| {
            ui.checkbox(&mut m.random_y, "");
        });
    });
    if take {
        st.mesh_templates = sel;
        st.message = Some((true, format!("{} Vorlage(n) übernommen", st.mesh_templates.len())));
    }
}
