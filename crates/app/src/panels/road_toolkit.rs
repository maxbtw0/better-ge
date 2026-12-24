//! Road Toolkit (Fenster → Map): Straßen aus Splines mit Fahrbahn, Linien, Kreuzungen, Abschnitten, AI-Verkehr und
//! Geländeanpassung. Logik in `scene::roads`, Viewport-Teil in [`crate::road_overlay`]. Plan:
//! `docs/plans/road-toolkit.md`.

mod surface;

use std::path::{Path, PathBuf};

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::roads::{
    ArmSettings, CentreIsland, Control, JunctionKind, LineStyle, Network, Road, RoadKind, Section, SectionKind, Side, Turn,
};
use scene::{MapDocument, NodeId};

use super::widgets::{self, form_row, group, Message, FOOTER_BUTTON};
use super::{OpenMap, PanelRequest};
use crate::dialog::bar;
use crate::keybinds::{Command, Keybinds};
use crate::road_models::{self, Reflector};
use crate::road_overlay::{arm_letter, section_color, RoadDraw, RoadViewState};
use crate::theme::Theme;

/// Gemeinsame Beschriftungsspalte.
const LABEL: f32 = 150.0;

/// Wo das gerade bearbeitete Pflaster hinkommt.
#[derive(Clone, Copy)]
enum PavingUse {
    Section(usize),
    /// Mittelinsel des Kreisverkehrs an dieser Stelle.
    Ring([f32; 2]),
}

pub struct RoadToolkitState {
    status: Message,
    surfaces: surface::SurfaceState,
    pavings: surface::SurfaceState,
    paving_use: Option<PavingUse>,
    /// Zuletzt benutzter Ordner der Modellauswahl.
    model_dir: Option<PathBuf>,
}

impl Default for RoadToolkitState {
    fn default() -> Self {
        Self { status: Default::default(), surfaces: Default::default(), pavings: surface::SurfaceState::pavings(), paving_use: None, model_dir: None }
    }
}

impl RoadToolkitState {
    /// Neue Map geöffnet.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

fn width(ui: &egui::Ui) -> [f32; 2] {
    [ui.available_width(), ui.spacing().interact_size.y]
}

/// Zahlenfeld über die ganze Eingabespalte.
fn number(ui: &mut egui::Ui, on: bool, label: &str, hint: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>) {
    form_row(ui, LABEL, label, hint, |ui| {
        ui.add_enabled_ui(on, |ui| ui.add_sized(width(ui), egui::DragValue::new(v).speed(speed).range(range).max_decimals(2))).inner.on_hover_text(hint);
    });
}

fn choice<T: Copy + PartialEq>(ui: &mut egui::Ui, on: bool, label: &str, hint: &str, v: &mut T, all: &[T], name: impl Fn(T) -> &'static str) {
    form_row(ui, LABEL, label, hint, |ui| {
        ui.add_enabled_ui(on, |ui| {
            egui::ComboBox::from_id_salt(label).width(ui.available_width()).truncate().selected_text(name(*v)).show_ui(ui, |ui| {
                for &x in all {
                    ui.selectable_value(v, x, name(x));
                }
            })
        });
    });
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

pub fn ui(
    ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, open: Option<&mut OpenMap>, theme: &Theme,
    requests: &mut Vec<PanelRequest>, keys: &Keybinds,
) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    if let Some((ok, text)) = view.note.take() {
        if ok { st.status.ok(text) } else { st.status.fail(text) }
    }
    let selected = view.selected(&o.map);
    let node = selected.map(|i| view.overview(&o.map).roads[i].road.node);
    egui::Panel::bottom("road_toolkit_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, view, &mut o.map, node, theme));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            // Gilt für die ganze Map und bestimmt, auf welcher Seite gefahren wird: deshalb ganz oben
            let mut left = o.map.road_network().left_hand_traffic;
            if ui.checkbox(&mut left, "Linksverkehr (ganze Map)").on_hover_text("Fahrspuren, Abbiegestreifen, Pfeile und Wartelinien wechseln die Seite.").changed() {
                let before = o.map.road_network();
                let net = Network { left_hand_traffic: left, ..before.clone() };
                let nodes = touched(view, &o.map, &before, &net);
                view.edit(&mut o.map, "Linksverkehr", false, &nodes, |m| m.set_road_network(&net));
            }
            // Gleiche Beschriftungen in mehreren Gruppen dürfen sich nicht in die Quere kommen
            ui.push_id("list", |ui| roads_group(ui, st, view, o, node, theme, requests, keys));
            let road = node.and_then(|n| o.map.road(n)).unwrap_or_else(|| view.template.clone());
            let mut new = road.clone();
            let mut net = o.map.road_network();
            let before = net.clone();
            ui.push_id("road", |ui| road_group(ui, st, o, &mut new, &mut net, node.is_some(), theme));
            ui.push_id("lines", |ui| lines_group(ui, &mut new, theme));
            if let Some(n) = node {
                ui.push_id("sections", |ui| sections_group(ui, st, view, o, n, &mut new, &mut net, theme));
            }
            ui.push_id("junction", |ui| junction_group(ui, st, view, o, &mut net, theme));
            ui.push_id("traffic", |ui| traffic_group(ui, &mut new, theme));
            ui.push_id("ground", |ui| ground_group(ui, o, &mut new, theme));
            let dragging = ui.ctx().dragged_id().is_some();
            if new != road {
                match node {
                    Some(n) => view.edit(&mut o.map, "Straße einstellen", dragging, &[n], |m| m.set_road(n, &new)),
                    None => view.template = Road { id: 0, sections: Vec::new(), ..new },
                }
            }
            if net != before {
                let nodes = touched(view, &o.map, &before, &net);
                view.edit(&mut o.map, "Kreuzung einstellen", dragging, &nodes, |m| m.set_road_network(&net));
            }
        });
    });
    if let Some(edited) = st.pavings.show(ui.ctx(), &o.map, theme) {
        apply_paving(st, view, o, node, &edited);
    }
    if let Some(edited) = st.surfaces.show(ui.ctx(), &o.map, theme) {
        let nodes: Vec<NodeId> = view.overview(&o.map).roads.iter().filter(|r| r.road.road.surface == edited.name).map(|r| r.road.node).chain(node).collect();
        view.edit(&mut o.map, "Straßenbelag ändern", false, &nodes, |m| {
            m.set_road_surface(&edited)?;
            match node.and_then(|n| m.road(n).map(|r| (n, r))) {
                Some((n, r)) => m.set_road(n, &Road { surface: edited.name.clone(), ..r }),
                None => Ok(()),
            }
        });
        if node.is_none() {
            view.template.surface = edited.name.clone();
        }
        st.status.ok(format!("Belag „{}“ übernommen", edited.name));
    }
}

/// Bearbeitetes Pflaster übernehmen und dort einsetzen, wo der Editor geöffnet wurde.
fn apply_paving(st: &mut RoadToolkitState, view: &mut RoadViewState, o: &mut OpenMap, node: Option<NodeId>, edited: &scene::roads::Surface) {
    let target = st.paving_use.take();
    let overview = view.overview(&o.map);
    let uses = |x: &Section| matches!(&x.kind, SectionKind::Sidewalk { paving, .. } | SectionKind::Island { paving, .. } if *paving == edited.name);
    let mut nodes: Vec<NodeId> = overview.roads.iter().filter(|r| r.road.road.sections.iter().any(uses)).map(|r| r.road.node).chain(node).collect();
    nodes.extend(overview.junctions.iter().filter(|j| j.is_roundabout()).flat_map(|j| &j.arms).map(|a| overview.roads[a.road].road.node));
    view.edit(&mut o.map, "Pflaster ändern", false, &nodes, |m| {
        m.set_road_paving(edited)?;
        match (target, node) {
            (Some(PavingUse::Section(i)), Some(n)) => {
                let Some(mut r) = m.road(n) else { return Ok(()) };
                if let Some(SectionKind::Sidewalk { paving, .. } | SectionKind::Island { paving, .. }) = r.sections.get_mut(i).map(|x| &mut x.kind) {
                    *paving = edited.name.clone();
                }
                m.set_road(n, &r)
            }
            (Some(PavingUse::Ring(pos)), _) => {
                let mut net = m.road_network();
                let mut j = net.junction_at(pos.into());
                j.paving = edited.name.clone();
                net.set_junction(j);
                m.set_road_network(&net)
            }
            _ => Ok(()),
        }
    });
    st.status.ok(format!("Pflaster „{}“ übernommen", edited.name));
}

/// Straßen, deren Aussehen sich mit dem Netz ändert.
fn touched(view: &mut RoadViewState, map: &MapDocument, before: &Network, after: &Network) -> Vec<NodeId> {
    let all = before.left_hand_traffic != after.left_hand_traffic;
    let changed = |j: &scene::roads::JunctionInfo| before.junction_at(j.pos) != after.junction_at(j.pos);
    let o = view.overview(map);
    if all {
        return o.roads.iter().map(|r| r.road.node).collect();
    }
    o.junctions.iter().filter(|j| changed(j)).flat_map(|j| &j.arms).map(|a| o.roads[a.road].road.node).collect()
}

fn footer(ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, map: &mut MapDocument, node: Option<NodeId>, theme: &Theme) {
    let waiting = view.overview(map).pending.clone();
    let mut apply = "Gelände, Foliage und Boden ändern sich erst mit „Generieren“.".to_string();
    if let Some(text) = view.pending_text(map) {
        let button = if waiting.len() == 1 && node == Some(waiting[0]) { "Generieren" } else { "Alle generieren" };
        apply = format!("Mit „{button}“ übernehmen.");
        ui.add(egui::Label::new(RichText::new(format!("{} {text}", icons::WARNING)).color(theme.accent.c()).strong()).truncate())
            .on_hover_text("Fahrbahn und Linien sind schon in der Map. Höhen, Foliage und Bodentextur ändern sich erst beim Generieren.");
    }
    st.status.show_in_footer(ui, theme, &apply);
    ui.horizontal(|ui| {
        ui.checkbox(&mut view.live, "Live-Vorschau").on_hover_text("Fahrbahn, Linien und Verkehr folgen sofort jeder Änderung. Das Gelände wird so angezeigt, wie „Generieren“ es formen würde, in der Map ändert es sich aber erst dann.");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = |text: &str| egui::Button::new(text).min_size(vec2(FOOTER_BUTTON, 0.0));
            let fill = theme.accent.c();
            let one = ui
                .add_enabled(node.is_some(), button("Generieren").fill(fill))
                .on_hover_text("Gewählte Straße samt Kreuzungen an ihrer Spline erzeugen und das Gelände anpassen. Eine verschobene Straße springt zurück; hängt sie woanders im Scenegraph, bleibt sie und es entsteht eine neue.")
                .on_disabled_hover_text("Erst eine Straße wählen");
            let any = !view.overview(map).roads.is_empty();
            let all = ui.add_enabled(any, button("Alle generieren"));
            let targets = if one.clicked() { Some(node.map(|n| vec![n])) } else { all.clicked().then_some(None) };
            if let Some(t) = targets {
                match map.generate_roads(t.as_deref(), true) {
                    Ok(r) => {
                        let mut text = format!("{} Straße(n), {} Kreuzung(en), {} Verkehrs-Spline(s) erzeugt", r.roads, r.junctions, r.traffic);
                        for n in &r.notes {
                            text.push_str(&format!(" · {n}"));
                        }
                        st.status.ok(text);
                    }
                    Err(e) => st.status.fail(format!("Generieren: {e}")),
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn roads_group(ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, o: &mut OpenMap, node: Option<NodeId>, theme: &Theme, requests: &mut Vec<PanelRequest>, keys: &Keybinds) {
    let rows: Vec<(NodeId, String, String)> = view.overview(&o.map).roads.iter().map(|r| {
        let length = r.axis.as_ref().map_or(0.0, |a| a.0.len());
        (r.road.node, r.road.name.clone(), format!("{} · {:.0} m", r.road.road.kind.label(), length))
    }).collect();
    group(ui, theme, "Straßen", |ui| {
        if rows.is_empty() {
            hint(ui, "Noch keine Straßen. „Zeichnen“ setzt die Spline, die Straße entsteht daraus.");
        }
        egui::ScrollArea::vertical().id_salt("roads").max_height(132.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (n, name, info) in &rows {
                let (rect, resp) = widgets::list_row(ui, 22.0, node == Some(*n), egui::Color32::TRANSPARENT, theme);
                let font = egui::TextStyle::Body.resolve(ui.style());
                let painter = ui.painter().with_clip_rect(rect);
                painter.text(rect.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, name, font.clone(), theme.text.c());
                painter.text(rect.right_center() - vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, info, font, theme.text_weak.c());
                let resp = resp.on_hover_text("Klick: wählen · Doppelklick: hinfliegen");
                if resp.clicked() {
                    o.map.selection.set([*n]);
                    view.section = None;
                }
                if resp.double_clicked() {
                    requests.push(PanelRequest::FocusSelection);
                }
            }
        });
        let third = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
        ui.horizontal(|ui| {
            let size = vec2(third, ui.spacing().interact_size.y + 2.0);
            let drawing = view.draw.as_ref().is_some_and(|d| d.extend.is_none());
            let extending = view.draw.as_ref().is_some_and(|d| d.extend.is_some());
            let r = ui.add(egui::Button::new(format!("{} Zeichnen", icons::PENCIL_SIMPLE_LINE)).selected(drawing).min_size(size));
            if r.on_hover_text("Neue Straße: Punkte aufs Terrain klicken. Sie übernimmt die Einstellungen der gewählten Straße, änderbar unter „Fahrbahn (nächste Straße)“. An vorhandenen Straßen rastet der Punkt ein, daraus wird eine Kreuzung.").clicked() {
                if drawing { view.draw = None } else { view.start_draw(&mut o.map) }
            }
            let r = ui.add_enabled(node.is_some(), egui::Button::new(format!("{} Verlängern", icons::ARROW_LINE_RIGHT)).selected(extending).min_size(size));
            r.context_menu(|ui| {
                if ui.button("Am Anfang verlängern").clicked() {
                    view.draw = node.map(|n| RoadDraw { extend: Some((n, true)), ..Default::default() });
                    ui.close();
                }
            });
            if r.on_hover_text("Weitere Punkte am Ende der Spline anhängen. Rechtsklick: am Anfang.").clicked() {
                view.draw = node.filter(|_| !extending).map(|n| RoadDraw { extend: Some((n, false)), ..Default::default() });
            }
            let r = ui.add_enabled(node.is_some(), egui::Button::new(format!("{} Löschen", icons::TRASH)).min_size(size));
            if r.on_hover_text("Spline und erzeugte Straße löschen. Das Gelände bleibt, wie es ist.").clicked() {
                if let Some(n) = node {
                    delete(st, view, &mut o.map, n);
                }
            }
        });
        if view.draw.is_some() {
            hint(ui, &format!(
                "Klick: Punkt · Doppelklick oder {}: fertig · {}: letzter Punkt weg · {}: abbrechen · Shift: nicht einrasten",
                keys.text(Command::FieldFinish), keys.text(Command::FieldRemovePoint), keys.text(Command::FieldCancel)
            ));
        }
    });
}

fn delete(st: &mut RoadToolkitState, view: &mut RoadViewState, map: &mut MapDocument, n: NodeId) {
    let name = map.name(n);
    let o = view.overview(map);
    let of = |i: usize| o.roads[i].road.node;
    // Nachbarn schließen danach ihre Einmündung
    let near: Vec<NodeId> = o.junctions.iter().filter(|j| j.arms.iter().any(|a| of(a.road) == n)).flat_map(|j| &j.arms).map(|a| of(a.road)).filter(|&x| x != n).collect();
    view.edit(map, "Straße löschen", false, &near, |m| m.delete_road(n));
    view.section = None;
    if view.note.is_none() {
        st.status.ok(format!("Straße „{name}“ gelöscht"));
    }
}

fn road_group(ui: &mut egui::Ui, st: &mut RoadToolkitState, o: &OpenMap, r: &mut Road, net: &mut Network, existing: bool, theme: &Theme) {
    group(ui, theme, if existing { "Fahrbahn" } else { "Fahrbahn (nächste Straße)" }, |ui| {
        let (mut kind, mut lanes) = (r.kind, r.lanes);
        choice(ui, true, "Straßenart", "Setzt übliche Breite, Belag, Linien und Tempo. An Kreuzungen läuft die höhere Straßenart durch.", &mut kind, &RoadKind::ALL, RoadKind::label);
        choice(ui, true, "Fahrstreifen", "Zweispurig: je Richtung eine Verkehrs-Spline. Einspurig: beide Richtungen teilen sich die Mitte.", &mut lanes, &[1, 2], |n| if n == 1 { "Einspurig" } else { "Zweispurig" });
        if (kind, lanes) != (r.kind, r.lanes) {
            let p = Road::preset(kind, lanes);
            *r = Road { id: r.id, sections: std::mem::take(&mut r.sections), ground: r.ground.clone(), traffic: if r.kind == RoadKind::Track { p.traffic } else { r.traffic && kind != RoadKind::Track }, one_way: r.one_way, ..p };
        }
        number(ui, true, "Breite (m)", "Fahrbahnbreite ohne Abbiegestreifen und Inseln.", &mut r.width, 0.02, 1.5..=40.0);
        form_row(ui, LABEL, "Belag", "Mitgelieferte Beläge aus dem Basegame oder ein eigener.", |ui| {
            st.surfaces.row_ui(ui, &o.map, net, &mut r.surface, theme);
        });
        ui.checkbox(&mut r.one_way, "Einbahnstraße (in Spline-Richtung)");
    });
}

fn lines_group(ui: &mut egui::Ui, r: &mut Road, theme: &Theme) {
    group(ui, theme, "Linien", |ui| {
        let on = r.kind != RoadKind::Track;
        let l = &mut r.lines;
        choice(ui, on, "Rand links", "Links in Richtung der Spline (S → E).", &mut l.left, &LineStyle::ALL, LineStyle::label);
        choice(ui, on, "Rand rechts", "Rechts in Richtung der Spline (S → E).", &mut l.right, &LineStyle::ALL, LineStyle::label);
        choice(ui, on, "Mitte, linke Hälfte", "Beide Hälften gesetzt: Doppellinie, z. B. links durchgezogen und rechts gestrichelt. Nur eine: eine Linie genau in der Mitte.", &mut l.centre_left, &LineStyle::ALL, LineStyle::label);
        choice(ui, on, "Mitte, rechte Hälfte", "Beide Hälften gesetzt: Doppellinie. Nur eine: eine Linie genau in der Mitte.", &mut l.centre_right, &LineStyle::ALL, LineStyle::label);
        let any = on && [l.left, l.right, l.centre_left, l.centre_right].iter().any(|s| *s != LineStyle::None);
        let dashed = on && [l.left, l.right, l.centre_left, l.centre_right].contains(&LineStyle::Dashed);
        number(ui, any, "Strichbreite (m)", "", &mut l.width, 0.005, 0.05..=1.0);
        number(ui, on && (l.left != LineStyle::None || l.right != LineStyle::None), "Randabstand (m)", "Abstand der Randlinie vom Fahrbahnrand.", &mut l.inset, 0.01, 0.0..=3.0);
        number(ui, dashed, "Strich (m)", "Länge eines Strichs. Außerorts üblich: 4 m Strich, 8 m Lücke.", &mut l.dash, 0.05, 0.5..=30.0);
        number(ui, dashed, "Lücke (m)", "", &mut l.gap, 0.05, 0.5..=50.0);
        ui.add_enabled(on && (l.centre_left != LineStyle::None || l.centre_right != LineStyle::None), egui::Checkbox::new(&mut l.yellow_centre, "Gelbe Mittellinie"));
    });
}

fn sections_group(ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, o: &mut OpenMap, node: NodeId, r: &mut Road, net: &mut Network, theme: &Theme) {
    let path = view.overview(&o.map).roads.iter().find(|x| x.road.node == node).and_then(|x| x.axis.as_ref().map(|a| a.0.clone()));
    let Some(path) = path else { return };
    view.section = view.section.filter(|&i| i < r.sections.len());
    group(ui, theme, "Abschnitte", |ui| {
        let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
        for pair in [
            [(SectionKind::sidewalk(), icons::PERSON_SIMPLE_WALK), (SectionKind::guardrail(), icons::BARRICADE)],
            [(SectionKind::posts(), icons::MAP_PIN_LINE), (SectionKind::island(), icons::ARROWS_OUT_LINE_HORIZONTAL)],
        ] {
            ui.horizontal(|ui| {
                for (kind, icon) in pair {
                    let b = ui.add_sized([half, ui.spacing().interact_size.y], egui::Button::new(format!("{icon} {}", kind.label())));
                    if b.on_hover_text(format!("{} hinzufügen. Danach im Viewport an den Enden ziehen, wo der Abschnitt beginnt und endet.", kind.label())).clicked() {
                        add_section(st, view, o, r, &path, kind);
                    }
                }
            });
        }
        if r.sections.is_empty() {
            hint(ui, "Gehweg, Leitplanke, Leitpfosten oder Verkehrsinsel für ein Teilstück hinzufügen.");
        }
        let mut remove = None;
        for (i, x) in r.sections.iter().enumerate() {
            let (rect, resp) = widgets::list_row(ui, 22.0, view.section == Some(i), egui::Color32::TRANSPARENT, theme);
            let font = egui::TextStyle::Body.resolve(ui.style());
            let painter = ui.painter().with_clip_rect(rect);
            painter.circle_filled(rect.left_center() + vec2(11.0, 0.0), 4.5, section_color(&x.kind));
            painter.text(rect.left_center() + vec2(24.0, 0.0), egui::Align2::LEFT_CENTER, x.kind.label(), font.clone(), theme.text.c());
            let side = if matches!(x.kind, SectionKind::Island { .. }) { "Mitte" } else { x.side.label() };
            let info = format!("{side} · {:.0} – {:.0} m", path.s_at(x.from), path.s_at(x.to));
            painter.text(rect.right_center() - vec2(30.0, 0.0), egui::Align2::RIGHT_CENTER, info, font, theme.text_weak.c());
            let bin = egui::Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), vec2(20.0, 18.0));
            let x = ui.interact(bin, ui.id().with(("remove", i)), egui::Sense::click()).on_hover_text("Abschnitt entfernen");
            let color = if x.hovered() { theme.text_strong.c() } else { theme.text_weak.c() };
            ui.painter().text(bin.center(), egui::Align2::CENTER_CENTER, icons::X, egui::TextStyle::Body.resolve(ui.style()), color);
            if x.clicked() {
                remove = Some(i);
            } else if resp.clicked() {
                view.section = if view.section == Some(i) { None } else { Some(i) };
            }
        }
        if let Some(i) = remove {
            r.sections.remove(i);
            view.section = None;
        }
        if let Some(i) = view.section {
            ui.separator();
            section_form(ui, st, o, (i, &mut r.sections[i]), net, &path, theme);
        }
    });
}

fn add_section(st: &mut RoadToolkitState, view: &mut RoadViewState, o: &OpenMap, r: &mut Road, path: &scene::roads::Path, mut kind: SectionKind) {
    let side = match &mut kind {
        SectionKind::Posts { model, .. } => {
            match default_posts(&o.map, Reflector::White) {
                Ok(m) => *model = m,
                Err(e) => st.status.fail(e),
            }
            Side::Both
        }
        SectionKind::Island { .. } => Side::Both,
        _ => Side::Right,
    };
    // Mittleres Stück der Straße; die Enden zieht man danach im Viewport
    let (len, part) = (path.len(), if matches!(kind, SectionKind::Posts { .. }) { path.len() } else { (path.len() * 0.4).clamp(20.0, 120.0).min(path.len()) });
    r.sections.push(Section { kind, side, from: path.t_at((len - part) * 0.5), to: path.t_at((len + part) * 0.5) });
    view.section = Some(r.sections.len() - 1);
}

fn default_posts(map: &MapDocument, kind: Reflector) -> Result<String, String> {
    let dir = map.path().and_then(Path::parent).ok_or("Leitpfosten: Die Map muss erst gespeichert sein, weil das Modell in ihren Ordner kopiert wird")?;
    let prefab = road_models::prefab_dir().ok_or("Leitpfosten: Kein mitgeliefertes Modell gefunden. Bitte unten ein eigenes wählen")?;
    if map.path_config().is_protected(&dir.join("roads")) {
        return Err("Leitpfosten: In Basegame-Ordner wird nichts kopiert".into());
    }
    road_models::install(&prefab, dir, kind).map_err(|e| format!("Leitpfosten: {e}"))
}

fn section_form(ui: &mut egui::Ui, st: &mut RoadToolkitState, o: &mut OpenMap, (index, x): (usize, &mut Section), net: &mut Network, path: &scene::roads::Path, theme: &Theme) {
    let island = matches!(x.kind, SectionKind::Island { .. });
    choice(ui, !island, "Seite", "In Richtung der Spline (S → E).", &mut x.side, &Side::ALL, Side::label);
    let (mut from, mut to) = (path.s_at(x.from), path.s_at(x.to));
    let old = (from, to);
    number(ui, true, "Beginn (m)", "Auch im Viewport ziehbar: Punkt am Anfang des farbigen Streifens.", &mut from, 0.2, 0.0..=path.len());
    number(ui, true, "Ende (m)", "Auch im Viewport ziehbar. Am Streifen selbst lässt sich der ganze Abschnitt verschieben.", &mut to, 0.2, 0.0..=path.len());
    if from != old.0 {
        x.from = path.t_at(from.min(to - 2.0).max(0.0));
    }
    if to != old.1 {
        x.to = path.t_at(to.max(from + 2.0).min(path.len()));
    }
    match &mut x.kind {
        SectionKind::Sidewalk { width, height, paving } => {
            number(ui, true, "Breite (m)", "", width, 0.02, 0.3..=15.0);
            number(ui, true, "Bordsteinhöhe (m)", "An freien Enden senkt sich der Gehweg ab. Ob er um Kreuzungsecken herumläuft, steht bei der Kreuzung.", height, 0.005, 0.02..=0.5);
            paving_row(ui, st, o, net, paving, PavingUse::Section(index), theme);
        }
        SectionKind::Guardrail { offset, model, length, turn, shift } => {
            number(ui, true, "Abstand (m)", "Abstand vom Fahrbahnrand.", offset, 0.02, 0.0..=10.0);
            let picked = model_row(ui, st, &o.map, model, "Erzeugte Leitplanke", theme);
            if let Some(file) = picked {
                match scene::roads::guardrail_model(&file, o.map.path_config()) {
                    Ok((l, t, s)) => (*length, *turn, *shift) = (l, t, s),
                    Err(e) => st.status.fail(format!("Leitplanken-Modell: {e}")),
                }
            }
            let own = !model.is_empty();
            number(ui, own, "Elementlänge (m)", "Abstand, in dem das Modell wiederholt wird. Aus dem Modell gemessen.", length, 0.01, 0.2..=100.0);
            number(ui, own, "Drehung (°)", "Dreht jedes Element, falls das Modell andersherum gebaut ist.", turn, 1.0, -360.0..=360.0);
        }
        SectionKind::Posts { offset, spacing, closer_in_curves, model } => {
            number(ui, true, "Abstand (m)", "Abstand vom Fahrbahnrand.", offset, 0.02, 0.0..=10.0);
            number(ui, true, "Pfostenabstand (m)", "Auf gerader Strecke sind 50 m üblich.", spacing, 0.5, 1.0..=500.0);
            ui.checkbox(closer_in_curves, "In Kurven dichter setzen").on_hover_text("Je enger der Radius, desto kleiner der Abstand (30 m bis 5 m).");
            model_row(ui, st, &o.map, model, "Kein Modell", theme);
            let ours = Reflector::of(model);
            form_row(ui, LABEL, "Reflektor", "Nur beim mitgelieferten Leitpfosten.", |ui| {
                let mut pick = None;
                ui.add_enabled_ui(road_models::prefab_dir().is_some(), |ui| {
                    let text = ours.map_or("Eigenes Modell", Reflector::label);
                    egui::ComboBox::from_id_salt("reflector").width(ui.available_width()).truncate().selected_text(text).show_ui(ui, |ui| {
                        for k in Reflector::ALL {
                            if ui.selectable_label(ours == Some(k), k.label()).clicked() {
                                pick = Some(k);
                            }
                        }
                    });
                });
                if let Some(k) = pick {
                    match default_posts(&o.map, k) {
                        Ok(m) => *model = m,
                        Err(e) => st.status.fail(e),
                    }
                }
            });
            if ours.is_some() {
                hint(ui, road_models::CREDIT);
            }
        }
        SectionKind::Island { width, taper, raised, paving } => {
            number(ui, true, "Breite (m)", "Um so viel wird die Fahrbahn breiter, damit die Fahrstreifen gleich breit bleiben.", width, 0.02, 0.5..=30.0);
            number(ui, true, "Verziehung (m)", "Länge, auf der die Fahrbahn an beiden Enden breiter wird.", taper, 0.2, 0.0..=200.0);
            ui.checkbox(raised, "Erhöht mit Bordstein").on_hover_text("Aus: aufgemalte Sperrfläche.");
            ui.add_enabled_ui(*raised, |ui| paving_row(ui, st, o, net, paving, PavingUse::Section(index), theme));
        }
    }
}

fn paving_row(ui: &mut egui::Ui, st: &mut RoadToolkitState, o: &OpenMap, net: &mut Network, paving: &mut String, target: PavingUse, theme: &Theme) {
    // Namen der ersten Fassung
    let mut name = net.paving(paving).name;
    let old = name.clone();
    form_row(ui, LABEL, "Pflaster", "Mitgeliefert oder aus einer eigenen Textur.", |ui| {
        if st.pavings.row_ui(ui, &o.map, net, &mut name, theme) {
            st.paving_use = Some(target);
        }
    });
    if name != old {
        *paving = name;
    }
}

/// Zeile mit Modell-Verweis; liefert die gewählte Datei.
fn model_row(ui: &mut egui::Ui, st: &mut RoadToolkitState, map: &MapDocument, model: &mut String, none: &str, theme: &Theme) -> Option<PathBuf> {
    form_row(ui, LABEL, "Modell", "Eigene i3d statt des Standards, z. B. für eine US-Map.", |ui| {
        let mut out = None;
        let h = ui.spacing().interact_size.y;
        let name = if model.is_empty() { none } else { model.rsplit('/').next().unwrap_or(model) };
        let w = ui.available_width() - 2.0 * (34.0 + ui.spacing().item_spacing.x);
        let label = egui::Label::new(RichText::new(name).color(if model.is_empty() { theme.text_weak.c() } else { theme.text.c() })).truncate();
        ui.add_sized([w, h], label).on_hover_text(if model.is_empty() { none } else { model.as_str() });
        if ui.add_sized([34.0, h], egui::Button::new(icons::FOLDER_OPEN)).on_hover_text("i3d wählen").clicked() {
            let mut d = crate::file_dialog::FileDialog::new().add_filter("i3d", &["i3d"]).set_title("Modell wählen");
            if let Some(dir) = st.model_dir.clone().or_else(|| map.path().and_then(Path::parent).map(Path::to_path_buf)) {
                d = crate::file_dialog::with_dir(d, &dir);
            }
            if let Some(p) = d.pick_file() {
                st.model_dir = p.parent().map(Path::to_path_buf);
                *model = map.path_config().to_i3d_filename(&map.base_dir(), &p);
                out = Some(p);
            }
        }
        if ui.add_enabled_ui(!model.is_empty(), |ui| ui.add_sized([34.0, h], egui::Button::new(icons::X))).inner.on_hover_text(none).clicked() {
            model.clear();
        }
        out
    })
}

fn junction_group(ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, o: &OpenMap, net: &mut Network, theme: &Theme) {
    let map = &o.map;
    // Mit gewählter Straße nur deren Kreuzungen
    let selected = view.selected(map);
    let all = view.overview(map).junctions.iter().any(|j| !j.is_joint());
    let list: Vec<_> = view.overview(map).junctions.iter().filter(|j| !j.is_joint() && selected.is_none_or(|i| j.arms.iter().any(|a| a.road == i))).cloned().collect();
    let names: Vec<String> = view.overview(map).roads.iter().map(|r| r.road.name.clone()).collect();
    let current = view.junction.and_then(|p| list.iter().min_by(|a, b| a.pos.distance(p).total_cmp(&b.pos.distance(p)))).filter(|j| view.junction.is_some_and(|p| p.distance(j.pos) < scene::roads::JUNCTION_MATCH));
    group(ui, theme, "Kreuzung", |ui| {
        if list.is_empty() && all {
            hint(ui, "Die gewählte Straße hat keine Kreuzung.");
            return;
        }
        if list.is_empty() {
            hint(ui, "Kreuzungen entstehen, wo ein Straßenende auf einer anderen Straße liegt oder sich zwei Straßen schneiden.");
            return;
        }
        let title = |j: &scene::roads::JunctionInfo| {
            let mut roads: Vec<&str> = j.arms.iter().map(|a| names[a.road].as_str()).collect();
            roads.dedup();
            roads.sort();
            roads.dedup();
            format!("{} {}", j.label(), roads.join(" / "))
        };
        form_row(ui, LABEL, "Auswahl", "Oder im Viewport auf den gelben Punkt klicken.", |ui| {
            egui::ComboBox::from_id_salt("junction").width(ui.available_width()).truncate().selected_text(current.map_or("Kreuzung wählen".into(), title)).show_ui(ui, |ui| {
                for j in &list {
                    if ui.selectable_label(current.is_some_and(|c| c.pos == j.pos), title(j)).clicked() {
                        view.junction = Some(j.pos);
                    }
                }
            });
        });
        let Some(j) = current else { return };
        view.junction = Some(j.pos);
        let mut s = net.junction_at(j.pos);
        let old = s.clone();
        choice(ui, true, "Bauart", "Ob T oder X, ergibt sich aus den Straßen; der Winkel ist beliebig.", &mut s.kind, &[JunctionKind::Crossing, JunctionKind::Roundabout], |k| match k {
            JunctionKind::Crossing => "Kreuzung / Einmündung",
            JunctionKind::Roundabout => "Kreisverkehr",
        });
        let ring = s.kind == JunctionKind::Roundabout;
        choice(ui, !ring, "Vorfahrt", "Bestimmt die Wartelinien der untergeordneten Zufahrten.", &mut s.control, &Control::ALL, Control::label);
        number(ui, true, "Eckradius (m)", "Größer für Mähdrescher und Gespanne.", &mut s.radius, 0.1, 0.5..=40.0);
        number(ui, ring, "Außenradius (m)", "", &mut s.ring_radius, 0.1, 8.0..=80.0);
        number(ui, ring, "Ringbreite (m)", "", &mut s.ring_width, 0.05, 3.0..=20.0);
        ui.label(RichText::new("Abbiegestreifen").strong());
        for (i, a) in j.arms.iter().enumerate() {
            let mut arm: ArmSettings = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            let two = map.roads().get(a.road).is_some_and(|r| r.road.lanes >= 2 && !r.road.one_way);
            form_row(ui, LABEL, &format!("{}  {}", arm_letter(i), names[a.road]), "Der Buchstabe steht im Viewport an der Zufahrt.", |ui| {
                let tick = |ui: &mut egui::Ui, turn: Turn, on: &mut bool, text: &str| {
                    let possible = !ring && two && j.has_turn(i, turn);
                    ui.add_enabled(possible, egui::Checkbox::new(on, text)).on_disabled_hover_text(if ring {
                        "Im Kreisverkehr gibt es keine Abbiegestreifen"
                    } else if !two {
                        "Nur an zweispurigen Straßen"
                    } else {
                        "In diese Richtung geht keine Straße ab"
                    });
                };
                tick(ui, Turn::Left, &mut arm.left, "Links");
                tick(ui, Turn::Right, &mut arm.right, "Rechts");
                let on = !ring && two && (arm.left || arm.right);
                ui.add_enabled_ui(on, |ui| ui.add_sized(width(ui), egui::DragValue::new(&mut arm.length).speed(0.2).range(5.0..=300.0).max_decimals(0).suffix(" m"))).inner.on_hover_text("Länge des Abbiegestreifens ohne Verziehung.");
            });
            if arm != before {
                s.set_arm(arm);
            }
        }
        let through = |i: usize| map.roads().get(j.arms[i].road).is_some_and(|r| r.road.lines.left != LineStyle::None || r.road.lines.right != LineStyle::None) && j.arms[i].through;
        let lined = !ring && (0..j.arms.len()).any(through);
        ui.add_enabled(lined, egui::Checkbox::new(&mut s.guide, "Randlinie gestrichelt über die Einmündung"))
            .on_hover_text("Führt die Randlinie der durchgehenden Straße an der Nebenstraße vorbei. Die Rundung in die Nebenstraße bleibt.")
            .on_disabled_hover_text("Dafür braucht die durchgehende Straße eine Randlinie");
        ui.label(RichText::new("Zebrastreifen (Breite, Abstand)").strong());
        for (i, a) in j.arms.iter().enumerate() {
            let mut arm = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            form_row(ui, LABEL, &format!("{}  {}", arm_letter(i), names[a.road]), "Der Buchstabe steht im Viewport an der Zufahrt.", |ui| {
                ui.add(egui::Checkbox::without_text(&mut arm.zebra)).on_hover_text("Gehwege senken sich am Überweg ab. Ist bis zur nächsten Kreuzung kein Platz, entfällt der Zebrastreifen.");
                let half = egui::vec2((ui.available_width() - ui.spacing().item_spacing.x) * 0.5, ui.spacing().interact_size.y);
                ui.add_enabled_ui(arm.zebra, |ui| {
                    ui.add_sized(half, egui::DragValue::new(&mut arm.zebra_width).speed(0.05).range(1.0..=12.0).max_decimals(1).suffix(" m")).on_hover_text("Breite in Fahrtrichtung, üblich sind 3 bis 4 m.");
                    ui.add_sized(half, egui::DragValue::new(&mut arm.zebra_gap).speed(0.05).range(0.0..=50.0).max_decimals(1).suffix(" m")).on_hover_text("Abstand vom Ende der Eckausrundung.");
                });
            });
            if arm != before {
                s.set_arm(arm);
            }
        }
        ui.label(RichText::new("Gehweg").strong());
        let none = "Dafür muss an einer der Straßen ein Gehweg bis an die Kreuzung reichen";
        let any = !j.corners.is_empty();
        ui.add_enabled(any, egui::Checkbox::new(&mut s.walk, "Um die Ecken führen")).on_hover_text("Ein Gehweg an dieser Kreuzung läuft um die Ecke in die andere Straße.").on_disabled_hover_text(none);
        number(ui, any && s.walk, "Weiterführen (m)", "So weit läuft der Gehweg hinter der Ecke noch weiter, wenn die andere Straße dort keinen eigenen hat.", &mut s.walk_length, 0.1, 0.0..=200.0);
        if any {
            ui.horizontal_wrapped(|ui| {
                for c in &j.corners {
                    let same = |k: &[(u32, bool); 2]| *k == c.key || *k == [c.key[1], c.key[0]];
                    let mut on = !s.walk_off.iter().any(same);
                    let text = format!("Ecke {}–{}", arm_letter(c.arms.0.min(c.arms.1)), arm_letter(c.arms.0.max(c.arms.1)));
                    if ui.add_enabled(s.walk, egui::Checkbox::new(&mut on, text)).on_hover_text("Die Buchstaben stehen im Viewport an den Zufahrten.").changed() {
                        s.walk_off.retain(|k| !same(k));
                        if !on {
                            s.walk_off.push(c.key);
                        }
                    }
                }
            });
        }
        if ring {
            ui.label(RichText::new("Mittelinsel").strong());
            choice(ui, true, "Fläche", "„Frei“ lässt Platz für Eigenes: „Generieren“ ändert dort weder Gelände noch Foliage und Boden, nur am Rand läuft das Gelände an die Fahrbahn an.", &mut s.island, &[CentreIsland::Paved, CentreIsland::Free], |k| match k {
                CentreIsland::Paved => "Gepflastert",
                CentreIsland::Free => "Frei",
            });
            let paved = s.island == CentreIsland::Paved;
            ui.add_enabled_ui(paved, |ui| paving_row(ui, st, o, net, &mut s.paving, PavingUse::Ring(s.pos), theme));
        }
        if s != old {
            net.set_junction(s);
        }
    });
}

fn traffic_group(ui: &mut egui::Ui, r: &mut Road, theme: &Theme) {
    group(ui, theme, "AI-Verkehr", |ui| {
        ui.checkbox(&mut r.traffic, "Verkehr auf dieser Straße").on_hover_text("Legt Fahrspur-Splines unter dem TrafficSystem-Node an, weil das Spiel sie nur dort liest. Fehlt der Node, wird er unter gameplay erstellt.");
        number(ui, r.traffic, "Tempo (km/h)", "speedLimit der Verkehrs-Splines. In Kreuzungen wird langsamer gefahren.", &mut r.speed, 0.5, 5.0..=200.0);
    });
}

fn ground_group(ui: &mut egui::Ui, o: &OpenMap, r: &mut Road, theme: &Theme) {
    group(ui, theme, "Gelände (beim Generieren)", |ui| {
        let g = &mut r.ground;
        ui.checkbox(&mut g.level, "Quer zur Straße einebnen").on_hover_text("Damit die Straße nicht nach links oder rechts kippt. Wird nicht zurückgesetzt, wenn die Straße später umzieht.");
        ui.checkbox(&mut g.follow_terrain, "Höhe folgt dem Gelände").on_hover_text("Aus: Die Höhe kommt genau von den Spline-Punkten (Shift+Ziehen ändert sie), z. B. für einen Damm.");
        number(ui, g.follow_terrain, "Glättung längs (m)", "Größer = weniger Wellen, dafür mehr Erdbewegung.", &mut g.smoothing, 0.2, 0.0..=200.0);
        number(ui, g.level, "Ebener Rand (m)", "Waagerechter Streifen neben Fahrbahn und Gehweg.", &mut g.shoulder, 0.05, 0.0..=50.0);
        number(ui, g.level, "Böschung (m)", "Breite des Übergangs zum vorhandenen Gelände.", &mut g.slope, 0.1, 0.0..=200.0);
        ui.checkbox(&mut g.clear_foliage, "Foliage entfernen");
        number(ui, g.clear_foliage, "Foliage-Rand (m)", "So weit neben der Straße wird mit entfernt.", &mut g.foliage_margin, 0.02, 0.0..=50.0);
        form_row(ui, LABEL, "Bodentextur", "Textur unter der Straße. Mit Beton oder Asphalt entstehen dort keine Reifenspuren.", |ui| {
            let text = if g.texture.is_empty() { "Nicht ändern" } else { g.texture.as_str() }.to_string();
            egui::ComboBox::from_id_salt("ground").width(ui.available_width()).truncate().selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut g.texture, String::new(), "Nicht ändern");
                for t in o.map.terrain_layers().map(|l| l.ground_textures()).unwrap_or_default() {
                    ui.selectable_value(&mut g.texture, t.name.clone(), &t.name);
                }
            });
        });
        number(ui, !g.texture.is_empty(), "Textur-Rand (m)", "So weit neben der Straße wird die Textur mit gesetzt.", &mut g.texture_margin, 0.02, 0.0..=50.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::glam::Vec3;

    /// Fenster mit gewählter Straße, offener Kreuzung und jedem Abschnitt zeichnen; liefert die Texte.
    fn show(width: f32, section: Option<usize>) -> (Vec<(String, egui::Rect)>, OpenMap) {
        let xml = r#"<i3D name="t" version="1.6"><Files></Files><Materials></Materials><Shapes></Shapes><Scene></Scene></i3D>"#;
        let mut map = MapDocument::from_document(i3dxml::Document::parse(xml).unwrap(), Some("D:/maps/t/t.i3d".into()), scene::PathConfig::with_game_dir("G:/game"));
        let points = |p: &[[f32; 2]]| p.iter().map(|p| Vec3::new(p[0], 0.0, p[1])).collect::<Vec<_>>();
        let mut road = Road::default();
        for kind in [SectionKind::sidewalk(), SectionKind::guardrail(), SectionKind::posts(), SectionKind::island()] {
            // Der Gehweg reicht über die Kreuzung bei 1.0
            let (side, to) = if matches!(kind, SectionKind::Sidewalk { .. }) { (Side::Both, 1.8) } else { (Side::Right, 0.8) };
            road.sections.push(Section { kind, side, from: 0.2, to });
        }
        let a = map.create_road(&points(&[[-80.0, 0.0], [0.0, 0.0], [80.0, 0.0]]), &road).unwrap();
        map.create_road(&points(&[[0.0, 4.0], [0.0, 90.0]]), &Road::preset(RoadKind::Side, 2)).unwrap();
        map.selection.set([a]);
        let mut o = OpenMap {
            table: Default::default(),
            sync: crate::render_sync::RenderSync::extract(&map, &Default::default()),
            refs: crate::references::RefLibrary::new(map.path_config().clone(), 1, std::sync::Arc::new(|| {})),
            terrain_tex: crate::terrain_tex::TerrainTexState::start(&map, || {}),
            foliage: crate::foliage::FoliageState::start(&map, || {}),
            map, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default(),
        };
        let mut view = RoadViewState::new();
        view.junction = Some(o.map.road_junctions()[0].pos);
        view.section = section;
        let (ctx, theme, mut st, keys) = (egui::Context::default(), Theme::default(), RoadToolkitState::default(), Keybinds::default());
        theme.apply(&ctx);
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 2600.0)));
        let mut texts = Vec::new();
        for _ in 0..3 {
            let out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |root| {
                ui(root, &mut st, &mut view, Some(&mut o), &theme, &mut Vec::new(), &keys);
            });
            texts = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
                _ => None,
            }).collect();
        }
        (texts, o)
    }

    #[test]
    fn everything_fits_a_narrow_window() {
        for section in [None, Some(0), Some(1), Some(2), Some(3)] {
            let (texts, _) = show(350.0, section);
            for name in ["Straßen", "Fahrbahn", "Linien", "Abschnitte", "Kreuzung", "AI-Verkehr", "Gelände (beim Generieren)", "Generieren"] {
                assert!(texts.iter().any(|t| t.0 == name), "{name} fehlt");
            }
            for (text, rect) in &texts {
                assert!(rect.right() <= 350.0 && rect.left() >= 0.0, "„{text}“ ragt hinaus: {rect:?} (Abschnitt {section:?})");
            }
        }
    }

    /// Bugreport: Linksverkehr soll ganz oben stehen, die Kreuzungsliste nur zur gewählten Straße gehören.
    #[test]
    fn left_hand_traffic_is_first_and_waiting_ground_is_announced() {
        let (texts, _) = show(420.0, None);
        let y = |name: &str| texts.iter().find(|t| t.0.contains(name)).unwrap_or_else(|| panic!("{name} fehlt")).1.top();
        assert!(y("Linksverkehr") < y("Straßen"));
        for name in ["Um die Ecken führen", "Weiterführen (m)", "Ecke ", "Zebrastreifen", "Randlinie gestrichelt"] {
            y(name);
        }
    }

    #[test]
    fn labels_share_one_left_edge() {
        let (texts, _) = show(420.0, None);
        let left: Vec<f32> = ["Straßenart", "Breite (m)", "Strichbreite (m)", "Bauart", "Tempo (km/h)", "Böschung (m)"]
            .map(|l| texts.iter().find(|t| t.0 == l).unwrap_or_else(|| panic!("{l} fehlt")).1.left()).to_vec();
        assert!(left.iter().all(|x| (x - left[0]).abs() < 1.5), "{left:?}");
    }

    #[test]
    fn drawing_the_window_changes_nothing() {
        let (_, o) = show(420.0, Some(1));
        assert_eq!(o.map.undo_label(), Some("Straße anlegen"));
    }
}
