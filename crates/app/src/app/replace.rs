use super::*;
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
                id: map
                    .node_id_attr(n)
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
            })
            .unwrap_or_default()
    }

    fn row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        map: &mut MapDocument,
        mode: Option<Mode>,
    ) -> bool {
        ui.label(label);
        let picked = ui
            .add_enabled(!map.selection.is_empty(), egui::Button::new("Übernehmen"))
            .on_hover_text("Aktives Objekt aus dem Szenenbaum übernehmen")
            .clicked();
        if picked {
            *self = Self::pick(map);
        }
        if ui
            .add_enabled(
                mode != Some(Mode::Id),
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("Name")
                    .desired_width(160.0),
            )
            .changed()
        {
            self.id.clear();
        }
        if ui
            .add_enabled(
                mode != Some(Mode::Name),
                egui::TextEdit::singleline(&mut self.id)
                    .hint_text("Node-ID")
                    .desired_width(74.0),
            )
            .changed()
        {
            self.name.clear();
        }
        let focus = ui
            .button("Anzeigen")
            .on_hover_text("Objekt auswählen und fokussieren")
            .clicked();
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
        let mut matches = map
            .nodes()
            .iter()
            .copied()
            .filter(|&n| map.name(n) == self.name);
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
            Mode::Id => self
                .search
                .id
                .parse()
                .ok()
                .and_then(|id| map.find_by_node_id(id))
                .into_iter()
                .collect(),
            Mode::Name => {
                if self.search.name.is_empty() {
                    return Err("Bitte einen Suchnamen eingeben.");
                }
                map.nodes()
                    .iter()
                    .copied()
                    .filter(|&n| map.name(n) == self.search.name)
                    .collect()
            }
            Mode::Selection => self.selection.clone(),
        };
        hits.retain(|&n| n != source && map.is_node(n));
        Ok((source, actions::top_level(map, &hits)))
    }
}

#[derive(Default)]
pub(super) struct Dialog {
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
        let map = &mut o.map;
        let mut open = true;
        egui::Window::new("Ersetzen")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                let q = &mut d.query;
                ui.horizontal(|ui| {
                    ui.label("Suchen nach");
                    ui.radio_value(&mut q.mode, Mode::Id, "Node-ID");
                    ui.radio_value(&mut q.mode, Mode::Name, "Name");
                    ui.radio_value(&mut q.mode, Mode::Selection, "Auswahl");
                });
                egui::Grid::new("replace_objects").show(ui, |ui| {
                    if q.mode == Mode::Selection {
                        ui.label("Suchen");
                        if ui.button("Übernehmen").clicked() {
                            q.selection = map.selection.nodes().to_vec();
                        }
                        ui.label(format!("{} markierte Objekte", q.selection.len()));
                        ui.end_row();
                    } else if q.search.row(ui, "Suchen", map, Some(q.mode)) {
                        self.panels.scenegraph.request_focus = true;
                    }
                    if q.template.row(ui, "Vorlage", map, None) {
                        self.panels.scenegraph.request_focus = true;
                    }
                });
                if q.mode != Mode::Selection && ui.button("Suche und Vorlage tauschen").clicked() {
                    std::mem::swap(&mut q.search, &mut q.template);
                }
                ui.separator();
                ui.label("Am Ziel behalten");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.keep.user, "Benutzerattribute");
                    ui.checkbox(&mut d.keep.physics, "Physische Attribute");
                    ui.checkbox(&mut d.keep.clip, "Clipdistanzen");
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.keep.name, "Namen");
                    ui.checkbox(&mut d.keep.locked, "Gesperrte Gruppen");
                });
                ui.weak("Node-ID und Transformation bleiben erhalten. Kinder werden mit ersetzt.");
                ui.separator();
                let revision = map.scene_revision();
                if d.cached
                    .as_ref()
                    .is_none_or(|(rev, old)| *rev != revision || old != q)
                {
                    d.cached = Some((revision, q.clone()));
                    d.message.clear();
                    d.hits.clear();
                    d.source = match q.matches(map) {
                        Ok((source, hits)) => {
                            d.hits = hits;
                            Some(source)
                        }
                        Err(e) => {
                            d.message = e.into();
                            None
                        }
                    };
                }
                if !d.message.is_empty() {
                    ui.label(&d.message);
                }
                ui.horizontal(|ui| {
                    let count = d.hits.len();
                    ui.label(format!("{count} Treffer"));
                    ui.add_enabled_ui(count > 0 && !map.in_transaction(), |ui| {
                        let one = ui
                            .button("Ersetzen")
                            .on_hover_text("Ersten Treffer ersetzen")
                            .clicked();
                        let all = ui.button("Alles ersetzen").clicked();
                        if one || all {
                            let Some(source) = d.source else { return };
                            let len = if all { count } else { 1 };
                            match map.replace_nodes(&d.hits[..len], source, d.keep) {
                                Ok(created) => {
                                    map.selection.set(created);
                                    d.hits.drain(..len);
                                    d.cached = Some((map.scene_revision(), q.clone()));
                                    d.message = format!("Ersetzt: {len}");
                                }
                                Err(e) => d.message = e.to_string(),
                            }
                        }
                    });
                });
            });
        if !open {
            self.replace = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
