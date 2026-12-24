//! Vehicle Toolkit und „Icons“ teilen sich XML-Auswahl, Kamera und Vorschaubild.
use super::*;
use crate::{panels::PanelRequest, workspace::Tab};
use std::sync::Arc;

fn select(st: &mut IconsState, file: IconFile) {
    st.settings.kind = IconKind::Store;
    st.shop = Some(file);
    st.batch = false;
    st.last = None;
    st.preview = None;
    st.empty = false;
    st.chosen[0] = None;
    st.confirm = None;
    st.vehicle_started = true;
}

/// Auch unvollständige Mods ohne Shop-Bild lassen sich mit der geöffneten I3D prüfen.
fn manual(st: &mut IconsState, o: &OpenMap, xml: PathBuf) -> Result<(), String> {
    let source = o.map.path().ok_or("Erst die Fahrzeug-I3D öffnen")?.to_owned();
    let config = crate::vehicle::Config::load(&xml)?;
    let doc = &config.xml;
    if doc.tag(doc.root()) != "vehicle" {
        return Err("Die XML beschreibt kein Fahrzeug.".into());
    }
    if let Some(name) = doc.find(doc.root(), "base").and_then(|b| doc.find(b, "filename")).and_then(|n| doc.element_text(n)) {
        let local = xml.parent().unwrap_or(Path::new(""));
        let paths = o.map.path_config();
        if !std::iter::once(local.to_owned())
            .chain(scene::paths::mod_root(&xml))
            .any(|base| scene::paths::same_file(&source, &paths.resolve(&base, name.trim())))
        {
            return Err(format!("Die XML verweist auf eine andere I3D ({name})."));
        }
    }
    let path = scene::icon::suggested_file(Some(&source), IconKind::Store);
    st.configs.insert(xml.clone(), Arc::new(config));
    select(st, IconFile { source, xml, path, kind: IconKind::Store });
    Ok(())
}

pub fn vehicle_toolkit(ui: &mut egui::Ui, st: &mut IconsState, open: Option<&OpenMap>, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label("Fahrzeug-I3D öffnen"));
        return;
    };
    sources(ui, st, o);
    let mut entries = shop_entries(st);
    entries.sort_by_key(|f| !st.targets.scene.as_ref().is_some_and(|p| p == &f.source));
    if !st.vehicle_started && st.shop.is_none() && st.save.is_empty() {
        if let Some(first) = entries.first().filter(|f| Some(&f.source) == st.targets.scene.as_ref()) {
            select(st, first.clone());
        }
    }
    let idle = st.save.is_empty() && !st.writer.busy();
    egui::Panel::bottom("vehicle_footer").frame(bar(theme)).show(ui, |ui| {
        st.status.show_in_footer(ui, theme, "Vorschau aus gespeicherten Dateien. Die XML bleibt unverändert.");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(st.shop.is_some() && idle, theme.primary_button("In Icons öffnen").min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                st.batch = false;
                requests.push(PanelRequest::ShowTab(Tab::Icons));
            }
            if ui.add_enabled(st.shop.is_some() && idle, egui::Button::new("Standard").min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                if let Some(f) = &st.shop {
                    st.configs.remove(&f.xml);
                }
                st.last = None;
            }
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_enabled_ui(idle, |ui| {
                group(ui, theme, "Fahrzeug", |ui| {
                    let mut current = st.shop.clone();
                    let all: Vec<_> = entries.iter().cloned().map(Some).collect();
                    choice(ui, "Shop-XML", "Derselbe Eintrag wird im Icon-Fenster gezeigt.", &mut current, &all, |opt| {
                        opt.as_ref().map(|f| f.xml.file_name().unwrap_or_default().to_string_lossy().into_owned()).unwrap_or_else(|| "Eintrag wählen".into())
                    });
                    if current != st.shop {
                        if let Some(file) = current {
                            select(st, file);
                        }
                    }
                    if ui.button("Fahrzeug-XML wählen …").on_hover_text("Auch bei Mods ohne Shop-Bild. Die XML muss zur offenen I3D passen.").clicked() {
                        let dialog = crate::file_dialog::FileDialog::new().add_filter("Fahrzeug-XML", &["xml"]);
                        if let Some(xml) = crate::file_dialog::with_dir(dialog, &o.map.base_dir()).pick_file() {
                            if let Some(file) = entries.iter().find(|f| scene::paths::same_file(&f.xml, &xml)) {
                                st.configs.remove(&file.xml);
                                select(st, file.clone());
                            } else if let Err(e) = manual(st, o, xml) {
                                st.status.fail(e);
                            }
                        }
                    }
                    if st.shop.is_none() && entries.is_empty() {
                        ui.label(if st.targets.files.get().is_none() && st.targets.scene.is_some() {
                            "Suche Shop-Einträge …"
                        } else {
                            "Keine Shop-XML gefunden. Fahrzeug-I3D mit zugehöriger XML öffnen."
                        });
                    }
                });
            });
            let Some(file) = st.shop.clone() else { return };
            st.vehicle_started = true;
            st.shown = true;
            group(ui, theme, "Vorschau", |ui| {
                preview_group(ui, st, o, theme);
                let opt = st.settings.options_mut();
                let before = opt.camera_y;
                number(ui, "Drehung Y (°)", "Gilt auch für das Shop-Bild.", &mut opt.camera_y, 0.5, -360.0..=360.0);
                if before != opt.camera_y {
                    st.last = None;
                    st.scene_changed = true;
                }
            });
            pose_group(ui, st, theme);
            let Some(config) = st.configs.get_mut(&file.xml) else { return };
            ui.add_enabled_ui(idle, |ui| {
                group(ui, theme, "Konfigurationen", |ui| {
                    if config.groups.is_empty() {
                        ui.label("Diese XML enthält keine Konfigurationsgruppen.");
                    }
                    for i in 0..config.groups.len() {
                        let g = &config.groups[i];
                        let mut selected = g.selected;
                        let count = g.labels.len();
                        ui.push_id(i, |ui| {
                            ui.add_enabled_ui(config.enabled(i) && count > 1, |ui| {
                                form_row(ui, LABEL, g.label(), &g.tag, |ui| {
                                    let w = (ui.available_width() - 2.0 * (26.0 + ui.spacing().item_spacing.x)).max(32.0);
                                    if ui.add_sized([26.0, ui.spacing().interact_size.y], egui::Button::new(icons::CARET_LEFT)).clicked() {
                                        selected = (selected + count - 1) % count;
                                    }
                                    egui::ComboBox::from_id_salt("variants").width(w).truncate().selected_text(&g.labels[selected]).show_ui(ui, |ui| {
                                        for (j, name) in g.labels.iter().enumerate() {
                                            ui.selectable_value(&mut selected, j, name);
                                        }
                                    });
                                    if ui.add_sized([26.0, ui.spacing().interact_size.y], egui::Button::new(icons::CARET_RIGHT)).clicked() {
                                        selected = (selected + 1) % count;
                                    }
                                });
                            });
                        });
                        if selected != g.selected {
                            Arc::make_mut(config).select(i, selected);
                            st.last = None;
                            st.empty = false;
                            st.confirm = None;
                        }
                    }
                });
            });
        });
    });
}
