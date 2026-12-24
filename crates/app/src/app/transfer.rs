//! Werkzeug „Attribute übertragen“ (Werkzeugleiste, Bearbeiten-Menü): Quelle auswählen, einschalten, Ziele anklicken.
//!
//! Solange das Fenster offen ist, überträgt jeder Klick auf ein Objekt im Viewport oder Scenegraph. Bei einer
//! Mehrfachauswahl (Strg/Umschalt) bekommen die neu hinzugekommenen Objekte die Attribute, in einem Undo-Schritt.
//! Die Übertragung selbst steht in `scene::attribute_transfer`.

use super::*;
use crate::dialog::{bar, dialog, Kind};
use crate::panels::widgets::{group, Message, FOOTER_BUTTON};
use scene::attribute_transfer::{Group, Groups};
use scene::NodeId;

const SIZE: egui::Vec2 = egui::vec2(420.0, 446.0);

const HINT: &str = "Ziele im Viewport oder Scenegraph anklicken, Esc beendet.";

fn pick_id() -> egui::Id {
    egui::Id::new("transfer-pick")
}

/// Von Viewport und Scenegraph gemeldet: `node` wurde angeklickt (die Auswahl ist oder wird in diesem Frame angepasst).
pub fn note_pick(ctx: &egui::Context, node: NodeId) {
    ctx.data_mut(|d| d.insert_temp(pick_id(), Some(node)));
}

pub(super) struct Tool {
    source: NodeId,
    groups: Groups,
    /// Auswahl im letzten Frame, um neu hinzugekommene Ziele zu erkennen.
    last: Vec<NodeId>,
    message: Message,
    pos: Option<egui::Pos2>,
}

impl Tool {
    fn new(map: &MapDocument, groups: Groups) -> Option<Self> {
        let source = map.selection.primary().filter(|&n| map.is_node(n))?;
        Some(Self { source, groups, last: map.selection.nodes().to_vec(), message: Message::default(), pos: None })
    }

    /// Ausgewählte Objekte ohne die Quelle.
    fn targets(&self, map: &MapDocument) -> Vec<NodeId> {
        map.selection.nodes().iter().copied().filter(|&n| n != self.source && map.is_node(n)).collect()
    }

    fn apply(&mut self, map: &mut MapDocument, targets: &[NodeId]) {
        if targets.is_empty() || map.in_transaction() {
            return;
        }
        if self.groups == Groups::NONE {
            self.message.fail("Bitte mindestens eine Gruppe ankreuzen");
            return;
        }
        let name = map.name(self.source);
        match map.transfer_attributes(self.source, targets, self.groups) {
            Ok(r) if r.applied == 0 => self.message.fail(format!("Von „{name}“ passt nichts auf diese(s) {} Objekt(e)", r.targets)),
            Ok(r) => self.message.ok(format!("Attribute von „{name}“ auf {r}")),
            Err(e) => self.message.fail(format!("Attribute übertragen: {e}")),
        }
    }

    /// Klick dieses Frames auswerten.
    fn follow(&mut self, map: &mut MapDocument, picked: Option<NodeId>) {
        if let Some(picked) = picked {
            let mut targets = self.targets(map);
            // ein Klick auf ein schon ausgewähltes Objekt zählt, ein mit Strg abgewähltes nicht
            targets.retain(|n| *n == picked || !self.last.contains(n));
            self.apply(map, &targets);
        }
        if self.last != map.selection.nodes() {
            self.last = map.selection.nodes().to_vec();
        }
    }

    /// `false`: Fenster schließen.
    fn show(&mut self, ctx: &egui::Context, map: &mut MapDocument, theme: &crate::theme::Theme) -> bool {
        let (mut close, mut apply) = (false, false);
        let mut pos = self.pos.take();
        let size = SIZE * (theme.font_size / 13.0).max(1.0);
        let (_, dismissed) = dialog(ctx, "attribute-transfer", "Attribute übertragen", size, &mut pos, Kind::Floating, theme, |ui| {
            egui::Panel::bottom("attribute-transfer-footer").frame(bar(theme)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let count = self.targets(map).len();
                    let button = theme.primary_button("Auf Auswahl anwenden").min_size(egui::vec2(FOOTER_BUTTON, 0.0));
                    apply = ui
                        .add_enabled(count > 0 && self.groups != Groups::NONE, button)
                        .on_hover_text(format!("{count} ausgewählte(s) Objekt(e), die Quelle zählt nicht mit"))
                        .on_disabled_hover_text("Außer der Quelle ist nichts ausgewählt")
                        .clicked();
                    close = ui.add(egui::Button::new("Schließen").min_size(egui::vec2(FOOTER_BUTTON, 0.0))).clicked();
                });
            });
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Frame::new().inner_margin(10).show(ui, |ui| self.content(ui, map, theme));
            });
        });
        self.pos = pos;
        if apply {
            let targets = self.targets(map);
            self.apply(map, &targets);
        }
        !(close || dismissed)
    }

    fn content(&mut self, ui: &mut egui::Ui, map: &MapDocument, theme: &crate::theme::Theme) {
        ui.spacing_mut().item_spacing.y = 8.0;
        group(ui, theme, "Quelle", |ui| {
            ui.horizontal(|ui| {
                let primary = map.selection.primary().filter(|&n| n != self.source && map.is_node(n));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui.add_enabled(primary.is_some(), egui::Button::new("Aktives Objekt")).on_hover_text("Das zuletzt ausgewählte Objekt wird zur Quelle");
                    if let Some(n) = primary.filter(|_| r.clicked()) {
                        self.source = n;
                        self.message = Message::default();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(map.name(self.source)).strong()).truncate()).on_hover_text(map.tag(self.source));
                    });
                });
            });
        });
        group(ui, theme, "Übertragen", |ui| {
            for g in Group::ALL {
                let has = map.transferable(self.source, g);
                ui.add_enabled(has, egui::Checkbox::new(self.groups.get_mut(g), g.label())).on_hover_text(hint(g)).on_disabled_hover_text("Die Quelle hat das nicht");
            }
        });
        // umbrechen statt kürzen: Am Ende steht, was übersprungen wurde
        let (ok, text) = self.message.0.as_ref().map_or((true, HINT), |(ok, text)| (*ok, text));
        ui.label(RichText::new(text).small().color(if ok { theme.text_weak.c() } else { theme.error.c() }));
    }
}

fn hint(g: Group) -> &'static str {
    match g {
        Group::Visibility => "Auch Objektmaske und Sichtbarkeitsbedingungen (Uhrzeit, Jahreszeit, Wetter)",
        Group::RigidBody => "Typ, Kollisionsfilter, Reibung, Dichte … Hat die Quelle keinen Rigid Body, verliert ihn auch das Ziel.",
        Group::Shape => "Schatten, doppelseitig, Decal, Occluder …",
        Group::Material => "Alle Slots nach ihrer Nummer, samt Shader-Parametern des Objekts. Hat das Ziel mehr Slots, behalten die übrigen ihr Material.",
        Group::UserAttributes => "Gleichnamige werden überschrieben, zusätzliche des Ziels bleiben",
        Group::Transform => "Position, Drehung und Skalierung relativ zur jeweiligen Gruppe",
    }
}

impl BetterGeApp {
    pub(super) fn toggle_transfer(&mut self) {
        if self.transfer.take().is_some() {
            return;
        }
        let Some(o) = &self.panels.open else { return };
        self.transfer = Tool::new(&o.map, self.config.transfer);
        // oben rechts im Viewport, dort verdeckt es weder Scenegraph noch Bildmitte
        let viewport = self.layout.dock.find_tab(&Tab::Viewport).and_then(|p| self.layout.dock.leaf(p.node_path()).ok()).map(|l| l.rect);
        if let (Some(t), Some(r)) = (&mut self.transfer, viewport) {
            let width = SIZE.x * (self.panels.theme.font_size / 13.0).max(1.0);
            t.pos = Some(egui::pos2((r.right() - width - 16.0).max(r.left()), r.top() + 72.0));
        }
    }

    /// Nach den Panels aufrufen; `enabled`: kein Dialog offen.
    pub(super) fn run_transfer(&mut self, ctx: &egui::Context, enabled: bool) {
        let picked = ctx.data_mut(|d| d.remove_temp::<Option<NodeId>>(pick_id())).flatten();
        let (Some(t), Some(o)) = (&mut self.transfer, &mut self.panels.open) else { return };
        if !o.map.is_node(t.source) {
            tracing::info!("Attribute übertragen beendet: Die Quelle gibt es nicht mehr");
            self.transfer = None;
            return;
        }
        if !enabled {
            return;
        }
        t.follow(&mut o.map, picked);
        let keep = t.show(ctx, &mut o.map, &self.panels.theme);
        self.config.transfer = t.groups;
        // Esc in einem abgetrennten Fenster; im Hauptfenster wertet es der Dialog aus
        let keys = &self.config.keybinds;
        let esc = self.layout.os_windows.iter().any(|w| ctx.input_for(w.viewport_id(), |i| i.events.iter().any(|e| keys.matches(e, Command::GizmoCancel))));
        if !keep || esc {
            self.transfer = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<i3D name="t" version="1.6"><Scene><TransformGroup name="s" clipDistance="9" nodeId="1"/><TransformGroup name="a" nodeId="2"/>
        <TransformGroup name="b" nodeId="3"/><TransformGroup name="c" nodeId="4"/></Scene></i3D>"#;

    fn setup() -> (MapDocument, [NodeId; 4], Tool) {
        let mut map = MapDocument::from_document(i3dxml::Document::parse(XML).unwrap(), None, Default::default());
        let nodes = ["s", "a", "b", "c"].map(|n| map.find_by_name(n).unwrap());
        map.selection.set([nodes[0]]);
        let tool = Tool::new(&map, Groups::default()).unwrap();
        (map, nodes, tool)
    }

    fn clip(map: &MapDocument, n: NodeId) -> bool {
        map.attr(n, "clipDistance").as_deref() == Some("9")
    }

    #[test]
    fn clicks_transfer_to_new_targets_only() {
        let (mut map, [s, a, b, c], mut t) = setup();
        // Auswahl ohne Klick (Undo, Skripte, Einfügen) überträgt nichts
        map.selection.set([a]);
        t.follow(&mut map, None);
        assert!(!clip(&map, a) && !map.can_undo());
        // Klick auf das schon ausgewählte Objekt
        t.follow(&mut map, Some(a));
        assert!(clip(&map, a) && !clip(&map, b));
        // Bereichsauswahl: ein Undo-Schritt für alle neuen
        map.selection.set([s, a, b, c]);
        t.follow(&mut map, Some(c));
        assert!(clip(&map, b) && clip(&map, c));
        assert!(map.undo() && clip(&map, a) && !clip(&map, b) && !clip(&map, c));
        // Abwählen mit Strg überträgt nicht
        map.selection.toggle(c);
        t.follow(&mut map, Some(c));
        assert!(!clip(&map, b) && !clip(&map, c));
        // Klick auf die Quelle auch nicht
        map.selection.set([s]);
        t.follow(&mut map, Some(s));
        assert!(!clip(&map, b));
    }

    #[test]
    fn window_fits_without_scrolling_and_escape_closes_it() {
        let (mut map, _, mut t) = setup();
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx);
        // längste Meldung: jede Gruppe übersprungen
        t.message.ok(format!("Attribute von „Kugel“ auf {}", scene::attribute_transfer::TransferReport {
            targets: 100, applied: 90, skipped: Group::ALL.map(|g| (g, 10)).to_vec(), kept_slots: 12,
        }));
        let mut visible = false;
        let mut run = |events: Vec<egui::Event>| {
            let (mut keep, screen) = (true, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| keep = t.show(ui.ctx(), &mut map, &theme));
            visible = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.starts_with("Attribute von") && s.clip_rect.contains_rect(t.visual_bounding_rect())));
            keep
        };
        assert!((0..3).all(|_| run(vec![])));
        let key = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        assert!(!run(vec![key]));
        assert!(visible, "Meldung ist abgeschnitten");
    }
}
