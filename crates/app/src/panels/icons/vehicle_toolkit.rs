//! Fenster „Config-Preview“: Konfigurationen eines Fahrzeugs direkt am offenen Modell zeigen ([`crate::vehicle::live`]).
//! „Icons“ verwendet dieselbe XML und Auswahl.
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
    st.broken = None;
}

/// Konfiguration des gewählten Eintrags einmal laden.
fn load(st: &mut IconsState) {
    let Some(xml) = st.shop.as_ref().map(|f| f.xml.clone()) else { return };
    if st.configs.contains_key(&xml) || st.broken.as_ref() == Some(&xml) {
        return;
    }
    match crate::vehicle::Config::load(&xml) {
        Ok(config) => {
            st.configs.insert(xml, Arc::new(config));
        }
        Err(e) => {
            st.status.fail(e);
            st.broken = Some(xml);
        }
    }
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

/// Auftrag eines Skripts ausführen.
fn run_request(st: &mut IconsState, o: &OpenMap, entries: &[IconFile]) -> Result<(), String> {
    let Some(r) = st.request.take() else { return Ok(()) };
    if let Some(xml) = r.xml {
        match entries.iter().find(|f| scene::paths::same_file(&f.xml, &xml)) {
            Some(file) => select(st, file.clone()),
            None => manual(st, o, xml)?,
        }
        load(st);
    }
    let config = st.shop.as_ref().and_then(|f| st.configs.get_mut(&f.xml)).ok_or("Keine Fahrzeug-XML zur offenen I3D")?;
    let config = Arc::make_mut(config);
    for (tag, number) in r.configs {
        let i = config.groups.iter().position(|g| g.tag == tag).ok_or_else(|| format!("Gruppe {tag} fehlt in der XML"))?;
        let count = config.groups[i].labels.len();
        if number > count {
            return Err(format!("{tag} hat nur {count} Variante(n)"));
        }
        config.select(i, number - 1);
    }
    config.pose.fold = r.fold.unwrap_or(config.pose.fold);
    config.pose.pipe = r.pipe.unwrap_or(config.pose.pipe);
    st.live.on = r.enabled;
    st.last = None;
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
    load(st);
    if st.request.as_ref().is_some_and(|r| r.xml.is_some() || st.shop.is_some() || st.targets.scene.is_none() || st.targets.files.get().is_some()) {
        if let Err(e) = run_request(st, o, &entries) {
            tracing::error!("Config-Preview: {e}");
            st.status.fail(e);
        }
    }
    let state = o.refs.attached_state();
    let hint = match state {
        _ if !st.live.on => "Vorschau aus: Das Modell zeigt den Stand der I3D.".to_string(),
        (0, 0) => "Vorschau an: I3D und XML bleiben unverändert.".to_string(),
        (0, failed) => format!("{failed} Bauteil(e) nicht ladbar, siehe Log."),
        (pending, _) => format!("Lade {pending} Bauteil(e) …"),
    };
    egui::Panel::bottom("vehicle_footer").frame(bar(theme)).show(ui, |ui| {
        st.status.show_in_footer(ui, theme, &hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(st.shop.is_some() && idle, theme.primary_button("In Icons öffnen").min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                st.batch = false;
                requests.push(PanelRequest::ShowTab(Tab::Icons));
            }
            if ui.add_enabled(st.shop.is_some() && idle, egui::Button::new("Standard").min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                if let Some(f) = &st.shop {
                    st.configs.remove(&f.xml);
                }
                st.broken = None;
                st.last = None;
            }
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let ready = st.shop.as_ref().is_some_and(|f| st.configs.contains_key(&f.xml));
            ui.add_enabled_ui(ready, |ui| {
                ui.checkbox(&mut st.live.on, "Live-Vorschau am Modell")
                    .on_hover_text("Zeigt die gewählte Konfiguration im Viewport. Ohne Haken gilt wieder die Sichtbarkeit der I3D, gespeichert wird davon nichts.");
            });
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
                                    let arrow = [26.0, ui.spacing().interact_size.y];
                                    if ui.add_sized(arrow, egui::Button::new(icons::CARET_LEFT)).clicked() {
                                        selected = (selected + count - 1) % count;
                                    }
                                    // Rechten Pfeil zuerst setzen: Das Auswahlfeld kürzt lange Namen erst auf die Restbreite.
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.add_sized(arrow, egui::Button::new(icons::CARET_RIGHT)).clicked() {
                                            selected = (selected + 1) % count;
                                        }
                                        let w = ui.available_width().max(32.0);
                                        egui::ComboBox::from_id_salt("variants").width(w).truncate().selected_text(&g.labels[selected]).show_ui(ui, |ui| {
                                            for (j, name) in g.labels.iter().enumerate() {
                                                ui.selectable_value(&mut selected, j, name);
                                            }
                                        });
                                    });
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
