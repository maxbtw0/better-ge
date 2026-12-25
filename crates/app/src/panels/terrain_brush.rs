//! Fenster „Terrain Brushes“ (Kategorie Map): Pinsel für Höhe, Textur, Foliage, Info-Layer und prozedurale Platzierung.
//! Aufbau angelehnt an das GE-Fenster „Terrain Bearbeitung“ (Abschnitte Pinsel, Modellieren, Rauschen, Erodieren,
//! Textur/Foliage/Info). Der Abschnitt „Pinsel“ ist in allen Reitern derselbe (gemeinsame Werte), nur die Höhe
//! ergänzt die Deckkraft je Maustaste. Zustand und Viewport-Werkzeug: [`crate::terrain_brush`].

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::PlaneKind;

use super::procedural::ProceduralPanel;
use super::{widgets, OpenMap, PanelRequest};
use crate::keybinds::{Command, Keybinds};
use crate::terrain_brush::{foliage_target, info_group, BrushState, BrushTab, ButtonOp, FoliageRemove, LimitCfg, LimitOptions, NoiseSettings, PenShape};
use crate::theme::Theme;

const LABEL_WIDTH: f32 = 110.0;
/// Größte Breite von Auswahlfeldern; in schmalen Fenstern füllen sie den Platz neben der Beschriftung.
const COMBO_WIDTH: f32 = 200.0;
/// Größte Höhe einer aufgeklappten Liste (rund 25 Einträge) und Mindestbreite der Liste „Ebene“.
const LIST_HEIGHT: f32 = 700.0;
const LIST_WIDTH: f32 = 240.0;

pub(super) fn section(ui: &mut egui::Ui, id: &str, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    widgets::section(ui, ("terrain_brush", id), title, open, |ui| widgets::grid(ui, ("terrain_brush_grid", id), add));
}

pub(super) fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    widgets::grid_row(ui, LABEL_WIDTH, label, hint, add);
}

fn slider(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, log: bool) {
    // Platz für das Zahlenfeld neben dem Regler
    ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(50.0, 140.0);
    ui.add(egui::Slider::new(v, range).logarithmic(log).clamping(egui::SliderClamping::Never).max_decimals(3));
}

/// Auswahlfeld, das nie breiter als das Fenster wird (`reserve` = Platz für weitere Elemente der Zeile).
pub(super) fn combo(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, text: String, reserve: f32, add: impl FnOnce(&mut egui::Ui)) {
    let width = (ui.available_width() - reserve).clamp(60.0, COMBO_WIDTH);
    let height = (ui.ctx().content_rect().height() * 0.8).min(LIST_HEIGHT);
    // `width` ist nur die Mindestbreite; lange Namen kürzt egui erst an der verfügbaren Breite
    ui.scope(|ui| {
        ui.set_max_width(width);
        egui::ComboBox::from_id_salt(("terrain_brush_combo", id)).width(width).truncate().selected_text(text).height(height).show_ui(ui, add);
    });
}

fn combo_str(ui: &mut egui::Ui, id: &str, value: &mut String, empty: &str, items: &[String]) {
    let text = if value.is_empty() { empty.to_string() } else { value.clone() };
    combo(ui, id, text, 0.0, |ui| {
        if !empty.is_empty() {
            ui.selectable_value(value, String::new(), empty);
        }
        for it in items {
            ui.selectable_value(value, it.clone(), it);
        }
    });
}

pub fn ui(
    ui: &mut egui::Ui, st: &mut BrushState, procedural: &mut ProceduralPanel, open: Option<&mut OpenMap>, theme: &Theme, keys: &Keybinds, requests: &mut Vec<PanelRequest>,
) {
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
            BrushTab::Placement => super::procedural_brush::sections(ui, procedural, st, o, theme, requests),
        }
        if tab.has_noise() {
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
        // Der Viewport zeigt die Einstellungen (Pinselkreis, Info-Layer), auch wenn dieses Fenster ausgelöst ist
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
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
    ui.horizontal_wrapped(|ui| {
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
    st.message.show(ui, theme);
    let _ = keys;
}

fn c(rgb: crate::theme::Rgb) -> egui::Color32 {
    egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

/// Abschnitt „Pinsel“: in jedem Reiter gleich aufgebaut und mit denselben Werten; die Höhe ergänzt die Deckkraft.
fn brush_section(ui: &mut egui::Ui, st: &mut BrushState, tab: BrushTab) {
    const BUTTONS: [&str; 3] = ["LMT", "MMT", "RMT"];
    let presets: Vec<String> = st.cfg.presets.iter().map(|p| p.name.clone()).collect();
    let mut load: Option<String> = None;
    let mut save = false;
    let mut delete = false;
    let mut create: Option<String> = None;
    section(ui, "brush", "Pinsel", true, |ui| {
        let pen = &mut st.cfg.pen;
        row(ui, "Größe", "Radius in m (Strg+Mausrad im Viewport)", |ui| slider(ui, &mut pen.size, 0.25..=200.0, true));
        row(ui, "Härte", "Anteil des Radius mit voller Stärke", |ui| slider(ui, &mut pen.hardness, 0.0..=1.0, false));
        row(ui, "Pinselart", "", |ui| {
            combo(ui, "shape", pen.shape.label().to_string(), 0.0, |ui| {
                for s in [PenShape::Round, PenShape::Square] {
                    ui.selectable_value(&mut pen.shape, s, s.label());
                }
            });
        });
        let b = st.cfg.brush_mut(tab);
        for (k, name) in BUTTONS.iter().enumerate() {
            row(ui, name, "Operation der linken/mittleren/rechten Maustaste („Kamera“ = Taste navigiert)", |ui| {
                combo(ui, ("op", k), b.buttons[k].label().to_string(), 0.0, |ui| {
                    for &op in ButtonOp::options(tab) {
                        ui.selectable_value(&mut b.buttons[k], op, op.label());
                    }
                });
            });
        }
        if tab == BrushTab::Height {
            for (k, name) in BUTTONS.iter().enumerate() {
                let used = b.buttons[k] != ButtonOp::Camera;
                row(ui, &format!("Deckkraft {name}"), "Stärke der Operation dieser Maustaste", |ui| {
                    ui.add_enabled_ui(used, |ui| slider(ui, &mut b.opacity[k], 0.0..=1.0, false));
                });
            }
        }
        row(ui, "Voreinstellung", "Pinsel-Einstellungen speichern und laden (gelten in allen Reitern)", |ui| {
            let sel = st.preset_sel.clone();
            let has = presets.contains(&sel);
            combo(ui, "preset", if has { sel.clone() } else { String::new() }, 100.0, |ui| {
                for p in &presets {
                    if ui.selectable_label(*p == sel, p).clicked() {
                        load = Some(p.clone());
                    }
                }
            });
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
                let r = ui.add(egui::TextEdit::singleline(name).hint_text("Name").desired_width(ui.available_width().min(140.0)));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Anlegen").clicked() || enter) && !name.trim().is_empty() {
                    create = Some(name.trim().to_string());
                }
                if ui.button("Abbrechen").clicked() {
                    create = Some(String::new());
                }
            });
        }
    });
    if let Some(name) = load {
        st.cfg.load_preset(&name, tab);
        st.preset_sel = name;
    }
    if save {
        let new = st.cfg.preset(&st.preset_sel, tab);
        if let Some(p) = st.cfg.presets.iter_mut().find(|p| p.name == new.name) {
            *p = new;
        }
    }
    if delete {
        let sel = std::mem::take(&mut st.preset_sel);
        st.cfg.presets.retain(|p| p.name != sel);
    }
    if let Some(name) = create {
        st.preset_new = None;
        if !name.is_empty() {
            let new = st.cfg.preset(&name, tab);
            st.cfg.presets.retain(|p| p.name != name);
            st.cfg.presets.push(new);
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
            combo(ui, "limit", h.replace_limit.label().to_string(), 0.0, |ui| {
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
        row(ui, "Aktivieren", "Stärke des Pinsels mit fBm-Rauschen modulieren", |ui| {
            ui.checkbox(&mut n.enabled, "");
        });
        let on = n.enabled;
        let row_on = |ui: &mut egui::Ui, label: &str, hint: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            row(ui, label, hint, |ui| {
                ui.add_enabled_ui(on, |ui| ui.horizontal_wrapped(|ui| add(ui)));
            });
        };
        row_on(ui, "Nur hinzufügen", "Nur auf die Operationen „Hinzufügen“ und „Ersetzen“ wirken", &mut |ui| {
            ui.checkbox(&mut n.only_add, "");
        });
        row_on(ui, "Saat", "", &mut |ui| {
            ui.add(egui::DragValue::new(&mut n.seed));
            if ui.button(icons::DICE_FIVE).on_hover_text("Zufällige Saat").clicked() {
                n.seed = (ui.input(|i| i.time) * 1e6) as u32 ^ 0x5bd1_e995;
            }
        });
        row_on(ui, "Beständigkeit", "", &mut |ui| slider(ui, &mut n.persistence, 0.0..=1.0, false));
        row_on(ui, "Frequenz", "1/m – kleiner = größere Flecken", &mut |ui| slider(ui, &mut n.frequency, 0.001..=4.0, true));
        row_on(ui, "Oktaven", "", &mut |ui| {
            ui.add(egui::DragValue::new(&mut n.octaves).range(1..=12));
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

/// Boden-Ebenen (z. B. `terrainDetail`). Ohne benannte Gruppen (Haufen: `terrainDetailHeight`) gibt es nichts zu malen.
fn ground_defs(o: &OpenMap) -> Vec<scene::PlaneDef> {
    o.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Detail && !d.groups.is_empty()).collect()
}

fn limit_rows(ui: &mut egui::Ui, st: &mut BrushState, o: &OpenMap, which: BrushTab, textures: &[String], foliage: &[String]) {
    let mut l: LimitOptions = if which == BrushTab::Texture { st.cfg.texture_opts.limit.clone() } else { st.cfg.foliage_opts.limit.clone() };
    row(ui, "Limit-To", "Nur malen, wo Neigung, Textur und Foliage passen", |ui| {
        ui.checkbox(&mut l.enabled, "aktiv");
    });
    let on = l.enabled;
    row(ui, "Neigung", "Nur malen, wo die Neigung (Grad) dazwischen liegt", |ui| {
        ui.add_enabled(on, egui::DragValue::new(&mut l.slope_start).range(0.0..=90.0).suffix("°"));
        ui.label("bis");
        ui.add_enabled(on, egui::DragValue::new(&mut l.slope_end).range(0.0..=90.0).suffix("°"));
    });
    row(ui, "Nur auf Textur", "Auf Textur limitieren", |ui| {
        ui.add_enabled_ui(on, |ui| combo_str(ui, &format!("limit_tex{}", which as u8), &mut l.texture, "–", textures));
    });
    row(ui, "Nur bei Foliage", "Grenze zum Foliage", |ui| {
        ui.add_enabled_ui(on, |ui| combo_str(ui, &format!("limit_fol{}", which as u8), &mut l.foliage, "–", foliage));
    });
    let names = if l.foliage.is_empty() { Vec::new() } else { st.state_names(o, &l.foliage).to_vec() };
    row(ui, "… mit Status", "Grenze zum Wachstumszustand dieser Foliage", |ui| {
        let max = foliage_target(&o.map, &l.foliage).map_or(0, |t| t.max_state());
        let label = |s: u32| if s == 0 { "beliebig".to_string() } else { state_label(&names, s) };
        ui.add_enabled_ui(on && !l.foliage.is_empty(), |ui| {
            combo(ui, ("limit_state", which as u8), label(l.foliage_state), 0.0, |ui| {
                for s in 0..=max.min(64) {
                    ui.selectable_value(&mut l.foliage_state, s, label(s));
                }
            });
        });
    });
    *(if which == BrushTab::Texture { &mut st.cfg.texture_opts.limit } else { &mut st.cfg.foliage_opts.limit }) = l;
}

/// „Zustand: Name“ (1-basiert) bzw. nur die Zahl.
fn state_label(names: &[String], s: u32) -> String {
    names.get((s as usize).wrapping_sub(1)).map_or(format!("{s}"), |n| format!("{s}: {n}"))
}

fn texture_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap) {
    let textures = texture_names(o);
    let foliage = foliage_names(o);
    section(ui, "texture", "Textur", true, |ui| {
        row(ui, "Textur", "CombinedLayer (Varianten 01/02 werden fleckig gemischt) oder einzelner Layer", |ui| {
            combo_str(ui, "tex_layer", &mut st.cfg.texture_opts.layer, "", &textures);
        });
        limit_rows(ui, st, o, BrushTab::Texture, &textures, &foliage);
    });
}

fn foliage_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap) {
    let textures = texture_names(o);
    let foliage = foliage_names(o);
    let grounds = ground_defs(o);
    section(ui, "foliage", "Foliage und Boden", true, |ui| {
        let f = st.cfg.foliage_opts.foliage.clone();
        let target = foliage_target(&o.map, &f);
        let channels = target.map_or(String::new(), |t| {
            if t.type_bits > 0 {
                format!("\nTyp {} in Kanal 0–{}, Zustand in Kanal {}–{}", t.type_index, t.type_bits - 1, t.type_bits, t.num_channels - 1)
            } else {
                format!("\nZustand in Kanal 0–{} (eigene Density Map)", t.num_channels - 1)
            }
        });
        row(ui, "Ebene", &format!("Feldboden oder FoliageType (Strg+R übernimmt den Wert unter dem Pinsel){channels}"), |ui| {
            let sel = &mut st.cfg.foliage_opts.foliage;
            combo(ui, "fol_type", sel.clone(), 0.0, |ui| {
                ui.set_min_width(LIST_WIDTH);
                let heading = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).weak().small());
                if !grounds.is_empty() {
                    heading(ui, "Boden");
                    for d in &grounds {
                        ui.selectable_value(sel, d.name.clone(), &d.name);
                    }
                    heading(ui, "Foliage");
                }
                for name in &foliage {
                    ui.selectable_value(sel, name.clone(), name);
                }
            });
        });
        if let Some(def) = grounds.iter().find(|d| d.name == st.cfg.foliage_opts.foliage) {
            ground_rows(ui, &mut st.cfg.foliage_opts, def);
            limit_rows(ui, st, o, BrushTab::Foliage, &textures, &foliage);
            return;
        }
        let names = if f.is_empty() { Vec::new() } else { st.state_names(o, &f).to_vec() };
        row(ui, "Status", "Wachstumszustand (Wert der Zustandsbits)", |ui| {
            let max = target.map_or(0, |t| t.max_state());
            let s = &mut st.cfg.foliage_opts.state;
            combo(ui, "fol_state", state_label(&names, (*s).max(1)), 0.0, |ui| {
                for v in 1..=max.clamp(1, 64) {
                    ui.selectable_value(s, v, state_label(&names, v));
                }
            });
        });
        row(ui, "Entfernen", "Was die Operation „Entfernen“ löscht", |ui| {
            let r = &mut st.cfg.foliage_opts.remove;
            combo(ui, "fol_remove", r.label().to_string(), 0.0, |ui| {
                for m in FoliageRemove::ALL {
                    ui.selectable_value(r, m, m.label()).on_hover_text(m.hint());
                }
            });
        });
        limit_rows(ui, st, o, BrushTab::Foliage, &textures, &foliage);
    });
}

/// Gruppe, Wert und Entfernen für eine Boden-Ebene.
fn ground_rows(ui: &mut egui::Ui, f: &mut crate::terrain_brush::FoliageOptions, def: &scene::PlaneDef) {
    let cur = info_group(def, &f.ground_group).map(|g| g.name.clone()).unwrap_or_default();
    let mut group = cur.clone();
    row(ui, "Gruppe", "GroundType = Bodentyp (Cultivated, Plowed …), GroundAngle = Bearbeitungsrichtung, Spraytype = Dünger", |ui| {
        combo(ui, "ground_group", cur.clone(), 0.0, |ui| {
            for g in &def.groups {
                ui.selectable_value(&mut group, g.name.clone(), &g.name);
            }
        });
    });
    let (_, options) = info_values(Some(def), &group);
    if group != cur {
        f.ground_group = group;
        if !options.iter().any(|x| x.0 == f.ground_value) {
            f.ground_value = options.iter().map(|x| x.0).find(|&v| v > 0).unwrap_or(0);
        }
    }
    row(ui, "Wert", "Was gemalt wird (Strg+R übernimmt den Wert unter dem Pinsel)", |ui| {
        let text = options.iter().find(|x| x.0 == f.ground_value).map_or(f.ground_value.to_string(), |x| x.1.clone());
        combo(ui, "ground_value", text, 0.0, |ui| {
            for (v, n) in &options {
                ui.selectable_value(&mut f.ground_value, *v, n).on_hover_text(format!("Wert {v}"));
            }
        });
    });
    row(ui, "Entfernen", "Was die Operation „Entfernen“ löscht", |ui| {
        combo(ui, "ground_remove", f.remove.ground_label().to_string(), 0.0, |ui| {
            for m in FoliageRemove::ALL {
                ui.selectable_value(&mut f.remove, m, m.ground_label()).on_hover_text(m.ground_hint());
            }
        });
    });
}

/// Werte, die das Auswahlfeld „Wert“ anbietet: die Namen aus der i3d, ohne solche die Zahlen des Kanalbereichs.
fn info_values(def: Option<&scene::PlaneDef>, group: &str) -> (u32, Vec<(u32, String)>) {
    let group = def.and_then(|d| info_group(d, group));
    let bits = group.map_or(def.map_or(8, |d| d.num_channels), |g| g.num_channels).clamp(1, 32);
    let max = terrain::grid::bit_mask(bits);
    let options = group.map(|g| g.options.clone()).unwrap_or_default();
    (max, if options.is_empty() { (0..=max.min(255)).map(|v| (v, v.to_string())).collect() } else { options })
}

fn info_section(ui: &mut egui::Ui, st: &mut BrushState, o: &mut OpenMap, keys: &Keybinds) {
    let defs: Vec<scene::PlaneDef> = o.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Info).collect();
    let i = &mut st.cfg.info_opts;
    section(ui, "info", "Info", true, |ui| {
        let before = (i.layer.clone(), i.group.clone());
        row(ui, "Ebene", "Info-Layer des Terrains", |ui| {
            let names: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
            combo_str(ui, "info_layer", &mut i.layer, "", &names);
        });
        let def = defs.iter().find(|d| d.name == i.layer);
        // Wie im GE: immer eine Gruppe aus der i3d (farmlands hat nur „Lands“)
        if let Some(cur) = def.and_then(|d| info_group(d, &i.group)).map(|g| g.name.clone()) {
            row(ui, "Gruppe", "Kanalgruppe des Info-Layers", |ui| {
                combo(ui, "info_group", cur.clone(), 0.0, |ui| {
                    for g in def.iter().flat_map(|d| &d.groups) {
                        if ui.selectable_label(g.name == cur, &g.name).clicked() {
                            i.group = g.name.clone();
                        }
                    }
                });
            });
        }
        let (max, options) = info_values(def, &i.group);
        if before != (i.layer.clone(), i.group.clone()) && !options.iter().any(|x| x.0 == i.value) {
            // Wert der vorigen Ebene gibt es hier nicht → erster Wert ungleich 0
            i.value = options.iter().map(|x| x.0).find(|&v| v > 0).unwrap_or(0);
        }
        row(ui, "Wert", "Aus der Liste wählen oder die Zahl eingeben (Strg+R übernimmt den Wert unter dem Pinsel)", |ui| {
            let cur = options.iter().find(|x| x.0 == i.value).map_or("–".to_string(), |x| x.1.clone());
            combo(ui, "info_value", cur, 60.0, |ui| {
                for (v, n) in &options {
                    ui.selectable_value(&mut i.value, *v, n).on_hover_text(format!("Wert {v}"));
                }
            });
            ui.add(egui::DragValue::new(&mut i.value).range(0..=max));
        });
        row(ui, "Entfernen", "An: löscht jeden Wert. Aus: löscht nur den gewählten Wert.", |ui| {
            ui.checkbox(&mut i.remove_any, "jeden Wert löschen");
        });
        row(ui, "Anzeigen", "Werte auf der ganzen Map einfärben (gewählter Wert kräftiger)", |ui| {
            ui.checkbox(&mut i.show, "im Viewport einfärben");
        });
        row(ui, "", "", |ui| {
            ui.label(RichText::new(format!("{} übernimmt den Wert unter dem Pinsel.", keys.text(Command::BrushPick))).weak().small());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_with_the_removed_mesh_tab_still_load() {
        let text = "(tab: Mesh, mesh_opts: (min_dist: 9.0, target: \"meshBrush\"), presets: [(name: \"a\", tab: Mesh)])";
        let c: crate::terrain_brush::BrushConfig = ron::from_str(text).unwrap();
        assert_eq!((c.tab, c.presets[0].tab), (BrushTab::Placement, BrushTab::Placement));
    }

    /// Jeder Reiter zeichnet ohne Map, mit Map ohne Terrain und nach Klicks auf die Reiter (kein Absturz).
    #[test]
    fn every_tab_renders() {
        let ctx = egui::Context::default();
        let theme = Theme::default();
        let keys = Keybinds::default();
        let mut st = BrushState::default();
        let xml = r#"<i3D name="t"><Scene><TransformGroup name="a" nodeId="1"/></Scene></i3D>"#;
        let mut o = open_map(xml);
        for tab in BrushTab::ALL {
            st.cfg.tab = tab;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| super::ui(ui, &mut st, &mut Default::default(), None, &theme, &keys, &mut Vec::new()));
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| super::ui(ui, &mut st, &mut Default::default(), Some(&mut o), &theme, &keys, &mut Vec::new()));
        }
        assert!(!st.changed, "nur Zeichnen ändert nichts");
        st.cfg.pen.size = 3.0;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| super::ui(ui, &mut st, &mut Default::default(), Some(&mut o), &theme, &keys, &mut Vec::new()));
    }

    const MAP: &str = r#"<i3D name="t"><Files><File fileId="1" filename="dem.png"/><File fileId="2" filename="farm.png"/><File fileId="3" filename="env.png"/><File fileId="4" filename="nav.png"/><File fileId="5" filename="fruits.png"/></Files>
<Scene><TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1"><Layers>
<InfoLayer name="environment" fileId="3" numChannels="4"><Group name="Area Type" firstChannel="0" numChannels="3"><Option value="0" name="Open Land"/><Option value="1" name="City"/></Group><Group name="Water" firstChannel="3" numChannels="1"><Option value="0" name="No Water"/><Option value="1" name="Near Water"/></Group></InfoLayer>
<InfoLayer name="farmlands" fileId="2" numChannels="8"><Group name="Lands" firstChannel="0" numChannels="8"><Option value="1" name="Farmland 1"/><Option value="2" name="Farmland 2"/></Group></InfoLayer>
<InfoLayer name="navigationCollision" fileId="4" numChannels="1"/>
<FoliageSystem cellSize="8"><FoliageMultiLayer densityMapId="5" numChannels="10" numTypeIndexChannels="5"><FoliageType name="aVeryLongFoliageTypeNameThatWouldWidenTheWindow"/><FoliageType name="wheat"/></FoliageMultiLayer></FoliageSystem>
</Layers></TerrainTransformGroup></Scene></i3D>"#;

    fn open_map(xml: &str) -> OpenMap {
        let map = scene::MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), None, scene::PathConfig::default());
        let table = crate::render_sync::MeshTable::default();
        let sync = crate::render_sync::RenderSync::extract(&map, &table);
        let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {}));
        let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
        let foliage = crate::foliage::FoliageState::start(&map, || {});
        OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() }
    }

    /// Zeichnet das Fenster `width` breit; Rückgabe: Texte mit ihrer Lage.
    fn texts(ctx: &egui::Context, st: &mut BrushState, o: &mut OpenMap, width: f32) -> Vec<(String, egui::Rect)> {
        let mut out = egui::FullOutput::default();
        // mehrere Bilder: Grid-Spalten stehen erst nach dem ersten fest
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1400.0))), ..Default::default() };
            out = ctx.run_ui(input, |root| super::ui(root, st, &mut Default::default(), Some(o), &Theme::default(), &Keybinds::default(), &mut Vec::new()));
        }
        fn collect(s: &egui::Shape, v: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Text(t) if !t.galley.text().is_empty() => v.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Vec(l) => l.iter().for_each(|s| collect(s, v)),
                _ => {}
            }
        }
        let mut v = Vec::new();
        out.shapes.iter().for_each(|s| collect(&s.shape, &mut v));
        v
    }

    fn has(t: &[(String, egui::Rect)], s: &str) -> bool {
        t.iter().any(|x| x.0 == s)
    }

    /// Nutzer-Feedback: Foliage-Reiter viel zu breit. Alle Reiter passen in ein 300 px schmales Fenster, und die
    /// Beschriftungsspalte bleibt schmal (Auswahlfelder direkt daneben).
    #[test]
    fn every_tab_fits_a_narrow_window() {
        let mut o = open_map(MAP);
        let mut st = BrushState::default();
        st.cfg.foliage_opts.foliage = "aVeryLongFoliageTypeNameThatWouldWidenTheWindow".into();
        st.cfg.info_opts.layer = "farmlands".into();
        for tab in BrushTab::ALL {
            st.cfg.tab = tab;
            let ctx = egui::Context::default();
            Theme::default().apply(&ctx);
            for (text, r) in texts(&ctx, &mut st, &mut o, 300.0) {
                assert!(r.right() <= 300.0, "{tab:?}: „{text}“ reicht bis {}", r.right());
            }
            let wide = texts(&ctx, &mut st, &mut o, 900.0);
            let op = wide.iter().find(|x| x.0 == "Hinzufügen").expect("Operation LMT");
            assert!(op.1.left() < 150.0, "{tab:?}: Auswahlfelder beginnen bei {}", op.1.left());
            if tab == BrushTab::Foliage {
                let f = wide.iter().find(|x| x.0.starts_with("aVeryLong") || x.0.starts_with("aVery")).expect("Foliage");
                assert!(f.1.left() < 150.0 && f.1.right() < 360.0, "Foliage: {:?}", f.1);
            }
        }
    }

    /// Der Pinsel ist in allen Reitern derselbe; nur die Höhe hat zusätzlich die Deckkraft.
    #[test]
    fn brush_section_is_the_same_on_every_tab_except_height_opacity() {
        let mut o = open_map(MAP);
        let mut st = BrushState::default();
        st.cfg.pen.size = 17.25;
        for tab in BrushTab::ALL {
            st.cfg.tab = tab;
            let ctx = egui::Context::default();
            let t = texts(&ctx, &mut st, &mut o, 400.0);
            for label in ["Größe", "17.25", "Härte", "Pinselart", "LMT", "MMT", "RMT", "Voreinstellung"] {
                assert!(has(&t, label), "{tab:?}: {label} fehlt");
            }
            assert_eq!(t.iter().any(|x| x.0.starts_with("Deckkraft")), tab == BrushTab::Height, "{tab:?}");
        }
        st.cfg.height.opacity = [0.2; 3];
        assert_eq!(st.cfg.brush(BrushTab::Height).opacity_for(BrushTab::Height, 0), 0.2);
        assert_eq!(st.cfg.brush(BrushTab::Info).opacity_for(BrushTab::Info, 0), 1.0);
    }

    /// Wie im GE: farmlands zeigt die Gruppe „Lands“ und den Namen aus der i3d – kein „alle Kanäle“.
    #[test]
    fn info_shows_group_and_value_names_from_the_i3d() {
        let mut o = open_map(MAP);
        let mut st = BrushState::default();
        st.cfg.tab = BrushTab::Info;
        st.cfg.info_opts.layer = "farmlands".into();
        st.cfg.info_opts.value = 2;
        let ctx = egui::Context::default();
        let t = texts(&ctx, &mut st, &mut o, 400.0);
        assert!(has(&t, "Lands") && has(&t, "Farmland 2") && !has(&t, "alle Kanäle"), "{t:?}");
        // Gruppe einer anderen Ebene (bzw. leer) → erste Gruppe der Ebene
        use crate::terrain_brush::info_target;
        assert_eq!(info_target(&o.map, "environment", "Lands"), Some((3, 0, 3)));
        assert_eq!(info_target(&o.map, "environment", "Water"), Some((3, 3, 1)));
        assert_eq!(info_target(&o.map, "navigationCollision", ""), Some((4, 0, 1)));
        // Ebene ohne benannte Werte: Zahlen als Liste
        let nav = o.map.plane_def_by_name("navigationCollision");
        assert_eq!(info_values(nav.as_ref(), ""), (1, vec![(0, "0".into()), (1, "1".into())]));
        assert!(!st.changed, "nur Zeichnen ändert nichts");
    }

    /// Der Foliage-Reiter bietet auch den Feldboden an, mit Gruppe und Wert statt Wachstumszustand.
    #[test]
    fn foliage_tab_offers_the_ground() {
        let detail = r#"<DetailLayer name="terrainDetail" densityMapId="5" numDensityMapChannels="7"><Group name="GroundType" firstChannel="0" numChannels="4"><Option value="2" name="Cultivated"/></Group></DetailLayer>
<DetailLayer name="terrainDetailHeight" densityMapId="5" numDensityMapChannels="12"/><FoliageSystem"#;
        let mut o = open_map(&MAP.replace("<FoliageSystem", detail));
        let mut st = BrushState::default();
        st.cfg.tab = BrushTab::Foliage;
        st.cfg.foliage_opts.foliage = "wheat".into();
        let list = open_combo(&mut st, &mut o, egui::vec2(400.0, 1000.0), "wheat");
        assert!(list.iter().any(|t| t == "terrainDetail") && !list.iter().any(|t| t == "terrainDetailHeight"), "{list:?}");
        st.cfg.foliage_opts.foliage = "terrainDetail".into();
        let t = texts(&egui::Context::default(), &mut st, &mut o, 400.0);
        assert!(has(&t, "GroundType") && has(&t, "Cultivated") && !has(&t, "Status"), "{t:?}");
        assert!(!st.changed, "nur Zeichnen ändert nichts");
    }

    /// Voreinstellung aus der Höhe: im Textur-Reiter gilt nur die Pinselspitze (dort gibt es kein „Glätten“).
    #[test]
    fn presets_share_the_pen_between_tabs() {
        let mut cfg = crate::terrain_brush::BrushConfig::default();
        cfg.pen.size = 33.0;
        cfg.height.opacity = [0.7; 3];
        let p = cfg.preset("a", BrushTab::Height);
        cfg.presets.push(p);
        cfg.pen.size = 1.0;
        cfg.height.opacity = [0.1; 3];
        let paint = cfg.paint.clone();
        cfg.load_preset("a", BrushTab::Texture);
        assert_eq!((cfg.pen.size, &cfg.paint, cfg.height.opacity), (33.0, &paint, [0.1; 3]));
        cfg.load_preset("a", BrushTab::Height);
        assert_eq!(cfg.height.opacity, [0.7; 3]);
    }

    /// Öffnet das Auswahlfeld mit dem Text `current` per Klick; Rückgabe: Texte innerhalb ihres sichtbaren Bereichs.
    fn open_combo(st: &mut BrushState, o: &mut OpenMap, size: egui::Vec2, current: &str) -> Vec<String> {
        let ctx = egui::Context::default();
        Theme::default().apply(&ctx);
        let run = |st: &mut BrushState, o: &mut OpenMap, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), events, ..Default::default() };
            let out = ctx.run_ui(input, |root| super::ui(root, st, &mut Default::default(), Some(o), &Theme::default(), &Keybinds::default(), &mut Vec::new()));
            let mut v = Vec::new();
            for c in &out.shapes {
                if let egui::Shape::Text(t) = &c.shape {
                    let r = t.visual_bounding_rect();
                    if c.clip_rect.y_range().contains(r.center().y) && !t.galley.text().is_empty() {
                        v.push((t.galley.text().to_string(), r));
                    }
                }
            }
            v
        };
        let mut shown = Vec::new();
        for _ in 0..3 {
            shown = run(st, o, Vec::new());
        }
        let p = shown.iter().find(|x| x.0 == current).expect("Auswahlfeld").1.center();
        for pressed in [true, false] {
            run(st, o, vec![egui::Event::PointerMoved(p), egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        for _ in 0..4 {
            shown = run(st, o, Vec::new());
        }
        shown.into_iter().map(|x| x.0).collect()
    }

    /// Nutzer-Feedback: Die Liste „Ebene“ im Foliage-Reiter zeigte nur etwa 2,5 Einträge.
    #[test]
    fn foliage_list_shows_many_entries() {
        let types: String = (0..40).map(|i| format!("<FoliageType name=\"plant{i:02}\"/>")).collect();
        let mut o = open_map(&MAP.replace("<FoliageType name=\"wheat\"/>", &types));
        for (height, min) in [(1400.0, 24), (1000.0, 24), (700.0, 18), (500.0, 13)] {
            let size = egui::vec2(400.0, height);
            let mut st = BrushState::default();
            st.cfg.tab = BrushTab::Foliage;
            st.cfg.foliage_opts.foliage = "plant00".into();
            let shown = open_combo(&mut st, &mut o, size, "plant00");
            let n = shown.iter().filter(|t| t.starts_with("plant")).count();
            assert!(n >= min, "{size:?}: nur {n} Einträge sichtbar");
        }
    }
}
