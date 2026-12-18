use super::*;
use crate::dialog::{bar, dialog, Kind};
use scene::{NodeId, ReplaceKeep};

#[derive(Default, Clone, Copy, PartialEq)]
enum Mode {
    #[default]
    Id,
    Name,
    Selection,
}

#[derive(Default, Clone, PartialEq)]
struct Object {
    name: String,
    id: String,
}

impl Object {
    fn pick(map: &MapDocument) -> Self {
        map.selection
            .primary()
            .filter(|&n| map.is_node(n))
            .map(|n| Self {
                name: map.name(n),
                id: map.node_id_attr(n).map(|id| id.to_string()).unwrap_or_default(),
            })
            .unwrap_or_default()
    }

    fn row(&mut self, ui: &mut egui::Ui, label: &str, map: &mut MapDocument, mode: Option<Mode>) -> bool {
        ui.label(label);
        let picked = ui
            .add_enabled(!map.selection.is_empty(), egui::Button::new(icons::ARROW_FAT_LINE_RIGHT))
            .on_hover_text("Aktives Objekt aus dem Szenenbaum übernehmen")
            .clicked();
        if picked {
            *self = Self::pick(map);
        }
        if ui
            .add_enabled(
                mode != Some(Mode::Id),
                egui::TextEdit::singleline(&mut self.name).hint_text("Name").desired_width(160.0),
            )
            .changed()
        {
            self.id.clear();
        }
        if ui
            .add_enabled(
                mode != Some(Mode::Name),
                egui::TextEdit::singleline(&mut self.id).hint_text("Node-ID").desired_width(74.0),
            )
            .changed()
        {
            self.name.clear();
        }
        let focus = ui.button(icons::CROSSHAIR).on_hover_text("Objekt auswählen und fokussieren").clicked();
        if focus {
            let node = if mode == Some(Mode::Name) || self.id.is_empty() {
                map.find_by_name(&self.name)
            } else {
                self.id.parse().ok().and_then(|id| map.find_by_node_id(id))
            };
            if let Some(n) = node {
                map.selection.set([n]);
                ui.end_row();
                return true;
            }
        }
        ui.end_row();
        false
    }

    fn resolve(&self, map: &MapDocument) -> Result<NodeId, &'static str> {
        if !self.id.is_empty() {
            return self
                .id
                .parse()
                .ok()
                .and_then(|id| map.find_by_node_id(id))
                .ok_or("Node-ID der Vorlage nicht gefunden.");
        }
        if self.name.is_empty() {
            return Err("Bitte eine Vorlage wählen.");
        }
        let mut matches = map.nodes().iter().copied().filter(|&n| map.name(n) == self.name);
        let first = matches.next().ok_or("Vorlage nicht gefunden.")?;
        if matches.next().is_some() {
            return Err("Mehrere Vorlagen mit diesem Namen. Bitte die Node-ID angeben.");
        }
        Ok(first)
    }
}

#[derive(Default, Clone, PartialEq)]
struct Query {
    mode: Mode,
    search: Object,
    template: Object,
    selection: Vec<NodeId>,
}

impl Query {
    fn matches(&self, map: &MapDocument) -> Result<(NodeId, Vec<NodeId>), &'static str> {
        let source = self.template.resolve(map)?;
        let mut hits = match self.mode {
            Mode::Id => self.search.id.parse().ok().and_then(|id| map.find_by_node_id(id)).into_iter().collect(),
            Mode::Name => {
                if self.search.name.is_empty() {
                    return Err("Bitte einen Suchnamen eingeben.");
                }
                map.nodes().iter().copied().filter(|&n| map.name(n) == self.search.name).collect()
            }
            Mode::Selection => self.selection.clone(),
        };
        hits.retain(|&n| n != source && map.is_node(n));
        Ok((source, actions::top_level(map, &hits)))
    }
}

#[derive(Default)]
pub(super) struct Dialog {
    pos: Option<egui::Pos2>,
    query: Query,
    keep: ReplaceKeep,
    cached: Option<(u64, Query)>,
    hits: Vec<NodeId>,
    source: Option<NodeId>,
    message: String,
}

impl BetterGeApp {
    pub(super) fn open_replace(&mut self) {
        if let Some(o) = &self.panels.open {
            let mut dialog = Dialog::default();
            dialog.query.search = Object::pick(&o.map);
            dialog.query.selection = o.map.selection.nodes().to_vec();
            if dialog.query.selection.len() > 1 {
                dialog.query.mode = Mode::Selection;
            }
            self.replace = Some(dialog);
        }
    }

    pub(super) fn show_replace(&mut self, ctx: &egui::Context) {
        let (Some(d), Some(o)) = (&mut self.replace, &mut self.panels.open) else {
            return;
        };
        if d.show(ctx, &mut o.map, &self.panels.theme, &mut self.panels.scenegraph.request_focus) {
            self.replace = None;
        }
    }
}

impl Dialog {
    fn show(&mut self, ctx: &egui::Context, map: &mut MapDocument, theme: &crate::theme::Theme, focus: &mut bool) -> bool {
        let d = self;
        let mut pos = d.pos;
        let scale = (theme.font_size / 13.0).max(1.0);
        let size = egui::vec2(520.0, 390.0) * scale;
        let (_, close) = dialog(ctx, "object-replace", "Ersetzen", size, &mut pos, Kind::Floating, theme, |ui| {
            let mut replace_count = 0;
            egui::Panel::bottom("object-replace-footer").frame(bar(theme)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let count = d.hits.len();
                    ui.label(format!("{count} Treffer"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(count > 0 && !map.in_transaction(), |ui| {
                            if ui.add(theme.primary_button("Alles ersetzen")).clicked() {
                                replace_count = count;
                            }
                            if ui.button("Ersetzen").on_hover_text("Ersten Treffer ersetzen").clicked() {
                                replace_count = 1;
                            }
                        });
                    });
                });
            });
            egui::ScrollArea::both().show(ui, |ui| {
                egui::Frame::new().inner_margin(14).show(ui, |ui| {
                    d.content(ui, map, focus, scale, replace_count);
                });
            });
        });
        d.pos = pos;
        close
    }
    fn content(&mut self, ui: &mut egui::Ui, map: &mut MapDocument, focus: &mut bool, scale: f32, replace_count: usize) {
        let q = &mut self.query;
        ui.horizontal(|ui| {
            egui::Grid::new("replace_objects").spacing([8.0, 6.0]).show(ui, |ui| {
                if q.mode == Mode::Selection {
                    ui.label("Suchen");
                    if ui.button(icons::ARROW_FAT_LINE_RIGHT).on_hover_text("Auswahl übernehmen").clicked() {
                        q.selection = map.selection.nodes().to_vec();
                    }
                    ui.label(format!("{} markierte Objekte", q.selection.len()));
                    ui.end_row();
                } else if q.search.row(ui, "Suchen", map, Some(q.mode)) {
                    *focus = true;
                }
                if q.template.row(ui, "Ersetzen", map, None) {
                    *focus = true;
                }
            });
            if ui
                .add_enabled(q.mode != Mode::Selection, egui::Button::new(icons::ARROWS_DOWN_UP))
                .on_hover_text("Suche und Vorlage tauschen")
                .clicked()
            {
                std::mem::swap(&mut q.search, &mut q.template);
            }
        });
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            ui.group(|ui| {
                ui.set_min_width(210.0 * scale);
                ui.strong("Behalten");
                ui.checkbox(&mut self.keep.user, "Benutzerattribute");
                ui.checkbox(&mut self.keep.physics, "Physische Attribute");
                ui.checkbox(&mut self.keep.clip, "Clipdistanzen");
                ui.checkbox(&mut self.keep.name, "Namen");
                ui.checkbox(&mut self.keep.locked, "Gesperrte Gruppen");
            });
            ui.group(|ui| {
                ui.set_min_width(160.0 * scale);
                ui.strong("Austauschmodus");
                ui.radio_value(&mut q.mode, Mode::Id, "Node-ID");
                ui.radio_value(&mut q.mode, Mode::Name, "Name");
                ui.radio_value(&mut q.mode, Mode::Selection, "Auswahl");
            });
        });
        let revision = map.scene_revision();
        if self.cached.as_ref().is_none_or(|(rev, old)| *rev != revision || old != q) {
            self.cached = Some((revision, q.clone()));
            self.message.clear();
            self.hits.clear();
            self.source = match q.matches(map) {
                Ok((source, hits)) => {
                    self.hits = hits;
                    Some(source)
                }
                Err(e) => {
                    self.message = e.into();
                    None
                }
            };
        }
        if replace_count > 0 && replace_count <= self.hits.len() {
            if let Some(source) = self.source {
                match map.replace_nodes(&self.hits[..replace_count], source, self.keep) {
                    Ok(created) => {
                        map.selection.set(created);
                        self.hits.drain(..replace_count);
                        self.cached = Some((map.scene_revision(), q.clone()));
                        self.message = format!("Ersetzt: {replace_count}");
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
        }
        ui.add_space(4.0);
        if self.message.is_empty() {
            ui.weak("Node-ID und Transformation bleiben erhalten. Kinder werden mit ersetzt.");
        } else {
            ui.label(&self.message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_uses_editor_title_bar() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx);
        let mut map = MapDocument::from_document(i3dxml::Document::parse("<i3D><Scene/></i3D>").unwrap(), None, Default::default());
        let mut dialog = Dialog::default();
        for _ in 0..3 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert!(!dialog.show(ui.ctx(), &mut map, &theme, &mut false));
            });
        }
        let title = egui::Id::new("object-replace").with("title-bar");
        assert!(
            ctx.read_response(title).is_some_and(|r| r.sense.senses_drag()),
            "Verschiebbare Editor-Titelleiste fehlt"
        );
    }

    #[test]
    fn search_modes_exclude_template_and_nested_targets() {
        let doc = i3dxml::Document::parse(
            r#"<i3D><Scene>
            <TransformGroup name="Tor" nodeId="1"><Shape name="Tor" nodeId="2"/></TransformGroup>
            <Shape name="Tor" nodeId="3"/><Shape name="Tor" nodeId="4"/>
        </Scene></i3D>"#,
        )
        .unwrap();
        let map = MapDocument::from_document(doc, None, Default::default());
        let roots = map.roots();
        let mut q = Query::default();
        q.template.name = "Tor".into();
        assert!(q.matches(&map).is_err());
        q.template.id = "4".into();
        q.search.id = "3".into();
        assert_eq!(q.matches(&map).unwrap().1, [roots[1]]);
        q.mode = Mode::Name;
        q.search.name = "Tor".into();
        assert_eq!(q.matches(&map).unwrap().1, roots[..2]);
        q.mode = Mode::Selection;
        q.selection = vec![roots[0], map.children(roots[0])[0], roots[2]];
        assert_eq!(q.matches(&map).unwrap().1, [roots[0]]);
    }
}
