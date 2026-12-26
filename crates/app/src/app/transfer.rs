//! Werkzeug „Attribute übertragen“ (Werkzeugleiste, Bearbeiten-Menü, Rechtsklick im Scenegraph): Quelle auswählen, einschalten, Ziele anklicken.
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

const HINT: &str = i18n::tn!("Click targets in the viewport or scenegraph, Esc ends.");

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
    /// `source`: `None` = aktives Objekt.
    fn new(map: &MapDocument, source: Option<NodeId>, groups: Groups) -> Option<Self> {
        let source = source.or_else(|| map.selection.primary()).filter(|&n| map.is_node(n))?;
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
            self.message.fail(t!("Please check at least one group"));
            return;
        }
        let name = map.name(self.source);
        match map.transfer_attributes(self.source, targets, self.groups) {
            Ok(r) if r.applied == 0 => self.message.fail(t!("Nothing of “{name}” fits these {} object(s)", r.targets)),
            Ok(r) => self.message.ok(t!("Attributes of “{name}” to {r}")),
            Err(e) => self.message.fail(t!("Transfer attributes: {e}")),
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
        let (_, dismissed) = dialog(ctx, "attribute-transfer", t!("Transfer attributes"), size, &mut pos, Kind::Floating, theme, |ui| {
            egui::Panel::bottom("attribute-transfer-footer").frame(bar(theme)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let count = self.targets(map).len();
                    let button = theme.primary_button(t!("Apply to selection")).min_size(egui::vec2(FOOTER_BUTTON, 0.0));
                    apply = ui
                        .add_enabled(count > 0 && self.groups != Groups::NONE, button)
                        .on_hover_text(t!("{count} selected object(s), the source does not count"))
                        .on_disabled_hover_text(t!("Nothing but the source is selected"))
                        .clicked();
                    close = ui.add(egui::Button::new(t!("Close")).min_size(egui::vec2(FOOTER_BUTTON, 0.0))).clicked();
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
        group(ui, theme, t!("Source"), |ui| {
            ui.horizontal(|ui| {
                let primary = map.selection.primary().filter(|&n| n != self.source && map.is_node(n));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui.add_enabled(primary.is_some(), egui::Button::new(t!("Active object"))).on_hover_text(t!("The last selected object becomes the source"));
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
        group(ui, theme, t!("Transfer"), |ui| {
            for g in Group::ALL {
                let has = map.transferable(self.source, g);
                ui.add_enabled(has, egui::Checkbox::new(self.groups.get_mut(g), g.label())).on_hover_text(hint(g)).on_disabled_hover_text(t!("The source does not have this"));
            }
        });
        // umbrechen statt kürzen: Am Ende steht, was übersprungen wurde
        let (ok, text) = self.message.0.as_ref().map_or((true, i18n::tr(HINT)), |(ok, text)| (*ok, text));
        ui.label(RichText::new(text).small().color(if ok { theme.text_weak.c() } else { theme.error.c() }));
    }
}

fn hint(g: Group) -> &'static str {
    match g {
        Group::Visibility => t!("Also object mask and visibility conditions (time, season, weather)"),
        Group::RigidBody => t!("Type, collision filter, friction, density … If the source has no rigid body, the target loses it too."),
        Group::Shape => t!("Shadows, double sided, decal, occluder …"),
        Group::Material => t!("All slots by number, including the shader parameters of the object. If the target has more slots, the remaining ones keep their material."),
        Group::UserAttributes => t!("Those with the same name are overwritten, additional ones of the target stay"),
        Group::Transform => t!("Position, rotation and scale relative to the respective group"),
    }
}

/// „Material kopieren“ aus dem Rechtsklickmenü: Der nächste Klick auf ein Objekt überträgt und beendet es.
pub(super) struct Quick {
    source: NodeId,
    /// Die Maustaste, mit der das Menü bedient wurde, ist losgelassen.
    armed: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Cancel,
    Copy(NodeId),
}

impl Quick {
    /// `clicked`: linke Maustaste in diesem Frame irgendwo losgelassen, `picked`: dabei getroffenes Objekt.
    fn step(&mut self, picked: Option<NodeId>, clicked: bool, escape: bool) -> Step {
        if !std::mem::replace(&mut self.armed, true) {
            return Step::Wait;
        }
        match picked {
            _ if escape => Step::Cancel,
            Some(n) if n != self.source => Step::Copy(n),
            Some(_) => Step::Cancel,
            None if clicked => Step::Cancel,
            None => Step::Wait,
        }
    }
}

impl BetterGeApp {
    pub(super) fn start_material_copy(&mut self, source: NodeId) {
        self.transfer = None;
        self.quick_copy = Some(Quick { source, armed: false });
    }

    fn run_quick_copy(&mut self, ctx: &egui::Context, picked: Option<NodeId>) {
        let (Some(q), Some(o)) = (&mut self.quick_copy, &mut self.panels.open) else { return };
        if !o.map.is_node(q.source) {
            self.quick_copy = None;
            return;
        }
        let keys = &self.config.keybinds;
        let windows = || self.layout.os_windows.iter().map(|w| w.viewport_id());
        let escape = keys.take(ctx, Command::GizmoCancel) || windows().any(|w| ctx.input_for(w, |i| i.events.iter().any(|e| keys.matches(e, Command::GizmoCancel))));
        let released = |i: &egui::InputState| i.pointer.button_released(egui::PointerButton::Primary);
        let clicked = ctx.input(released) || windows().any(|w| ctx.input_for(w, released));
        let name = o.map.name(q.source);
        match q.step(picked, clicked, escape) {
            Step::Wait => {
                let text = t!("Copy material of “{name}”: click target object · {} or a click next to it cancels", keys.text(Command::GizmoCancel));
                let theme = &self.panels.theme;
                egui::Area::new(egui::Id::new("quick-copy")).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_TOP, [0.0, 84.0]).interactable(false).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).stroke(egui::Stroke::new(1.5, theme.accent.c())).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(format!("{}  {text}", egui_phosphor::regular::COPY)).color(theme.text_strong.c())).extend());
                    });
                });
                return;
            }
            Step::Cancel => tracing::info!("{}", t!("Copy material cancelled")),
            Step::Copy(target) => match o.map.transfer_attributes(q.source, &[target], Groups { material: true, ..Groups::NONE }) {
                Ok(r) if r.applied == 0 => tracing::error!("{}", t!("Material of “{name}” does not fit “{}”", o.map.name(target))),
                Ok(_) => tracing::info!(success = true, "{}", t!("Material of “{name}” copied to “{}”", o.map.name(target))),
                Err(e) => tracing::error!("{}", t!("Copy material: {e}")),
            },
        }
        self.quick_copy = None;
        ctx.request_repaint();
    }

    pub(super) fn toggle_transfer(&mut self) {
        if self.transfer.take().is_none() {
            self.open_transfer(None);
        }
    }

    /// Öffnet das Werkzeug mit `source` (`None` = aktives Objekt) als Quelle.
    pub(super) fn open_transfer(&mut self, source: Option<NodeId>) {
        self.quick_copy = None;
        let Some(o) = &self.panels.open else { return };
        self.transfer = Tool::new(&o.map, source, self.config.transfer);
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
        self.run_quick_copy(ctx, picked);
        let (Some(t), Some(o)) = (&mut self.transfer, &mut self.panels.open) else { return };
        if !o.map.is_node(t.source) {
            tracing::info!("{}", t!("Transfer attributes ended: the source no longer exists"));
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
        let tool = Tool::new(&map, None, Groups::default()).unwrap();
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

    /// Rechtsklick im Scenegraph: Quelle ist das angeklickte Objekt, auch wenn ein anderes aktiv ist.
    #[test]
    fn context_menu_uses_the_clicked_object_as_source() {
        let (map, [s, a, ..], t) = setup();
        assert_eq!(t.source, s);
        assert_eq!(Tool::new(&map, Some(a), Groups::default()).unwrap().source, a);
    }

    #[test]
    fn quick_copy_takes_one_click_or_is_cancelled() {
        let (_, [s, a, ..], _) = setup();
        let start = || Quick { source: s, armed: false };
        let mut q = start();
        assert_eq!(q.step(None, true, false), Step::Wait, "Klick auf den Menüeintrag");
        assert_eq!(q.step(None, false, false), Step::Wait);
        assert_eq!(q.step(Some(a), true, false), Step::Copy(a));
        for (picked, clicked, escape) in [(None, true, false), (Some(s), true, false), (None, false, true)] {
            let mut q = start();
            q.step(None, true, false);
            assert_eq!(q.step(picked, clicked, escape), Step::Cancel);
        }
    }

    #[test]
    fn window_fits_without_scrolling_and_escape_closes_it() {
        let (mut map, _, mut t) = setup();
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx);
        // längste Meldung: jede Gruppe übersprungen
        t.message.ok(format!("Attributes of “Kugel” to {}", scene::attribute_transfer::TransferReport {
            targets: 100, applied: 90, skipped: Group::ALL.map(|g| (g, 10)).to_vec(), kept_slots: 12,
        }));
        let mut visible = false;
        let mut run = |events: Vec<egui::Event>| {
            let (mut keep, screen) = (true, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| keep = t.show(ui.ctx(), &mut map, &theme));
            visible = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.starts_with("Attributes of") && s.clip_rect.contains_rect(t.visual_bounding_rect())));
            keep
        };
        assert!((0..3).all(|_| run(vec![])));
        let key = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        assert!(!run(vec![key]));
        assert!(visible, "Meldung ist abgeschnitten");
    }
}
