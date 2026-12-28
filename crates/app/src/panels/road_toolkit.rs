//! Road Toolkit (Fenster → Map): Straßen aus Splines mit Fahrbahn, Linien, Kreuzungen, Abschnitten, AI-Verkehr und
//! Geländeanpassung. Logik in `scene::roads`, Viewport-Teil in [`crate::road_overlay`]. Plan:
//! `docs/plans/road-toolkit.md`.

mod surface;

use std::path::{Path, PathBuf};

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::roads::{
    surface_label, ArmSettings, CentreIsland, Control, Flow, JunctionKind, LineStyle, Network, Road, RoadKind, Section, SectionKind, Side, Turn,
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
        ui.centered_and_justified(|ui| ui.label(RichText::new(t!("No I3D loaded")).weak()));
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
            if ui.checkbox(&mut left, t!("Left-hand traffic (whole map)")).on_hover_text(t!("Lanes, turning lanes, arrows and yield lines switch sides.")).changed() {
                let before = o.map.road_network();
                let net = Network { left_hand_traffic: left, ..before.clone() };
                let nodes = touched(view, &o.map, &before, &net);
                view.edit(&mut o.map, t!("Left-hand traffic"), false, &nodes, |m| m.set_road_network(&net));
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
            ui.push_id("wear", |ui| wear_group(ui, &mut new, &net, theme));
            ui.push_id("ground", |ui| ground_group(ui, o, &mut new, theme));
            ui.push_id("blending", |ui| blending_group(ui, &mut net, theme));
            let dragging = ui.ctx().dragged_id().is_some();
            if new != road {
                match node {
                    Some(n) => view.edit(&mut o.map, t!("Adjust road"), dragging, &[n], |m| m.set_road(n, &new)),
                    None => view.template = Road { id: 0, sections: Vec::new(), ..new },
                }
            }
            if net != before {
                let nodes = touched(view, &o.map, &before, &net);
                view.edit(&mut o.map, t!("Adjust junction"), dragging, &nodes, |m| m.set_road_network(&net));
            }
        });
    });
    if let Some(edited) = st.pavings.show(ui.ctx(), &o.map, theme) {
        apply_paving(st, view, o, node, &edited);
    }
    if let Some(edited) = st.surfaces.show(ui.ctx(), &o.map, theme) {
        let nodes: Vec<NodeId> = view.overview(&o.map).roads.iter().filter(|r| r.road.road.surface == edited.name).map(|r| r.road.node).chain(node).collect();
        view.edit(&mut o.map, t!("Change road surface"), false, &nodes, |m| {
            m.set_road_surface(&edited)?;
            match node.and_then(|n| m.road(n).map(|r| (n, r))) {
                Some((n, r)) => m.set_road(n, &Road { surface: edited.name.clone(), ..r }),
                None => Ok(()),
            }
        });
        if node.is_none() {
            view.template.surface = edited.name.clone();
        }
        st.status.ok(t!("Surface “{}” applied", edited.name));
    }
}

/// Bearbeitetes Pflaster übernehmen und dort einsetzen, wo der Editor geöffnet wurde.
fn apply_paving(st: &mut RoadToolkitState, view: &mut RoadViewState, o: &mut OpenMap, node: Option<NodeId>, edited: &scene::roads::Surface) {
    let target = st.paving_use.take();
    let overview = view.overview(&o.map);
    let uses = |x: &Section| matches!(&x.kind, SectionKind::Sidewalk { paving, .. } | SectionKind::Island { paving, .. } if *paving == edited.name);
    let mut nodes: Vec<NodeId> = overview.roads.iter().filter(|r| r.road.road.sections.iter().any(uses)).map(|r| r.road.node).chain(node).collect();
    nodes.extend(overview.junctions.iter().filter(|j| j.is_roundabout()).flat_map(|j| &j.arms).map(|a| overview.roads[a.road].road.node));
    view.edit(&mut o.map, t!("Change paving"), false, &nodes, |m| {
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
    st.status.ok(t!("Paving “{}” applied", edited.name));
}

/// Straßen, deren Aussehen sich mit dem Netz ändert.
fn touched(view: &mut RoadViewState, map: &MapDocument, before: &Network, after: &Network) -> Vec<NodeId> {
    let all = before.left_hand_traffic != after.left_hand_traffic || before.blending != after.blending;
    let changed = |j: &scene::roads::JunctionInfo| before.junction_at(j.pos) != after.junction_at(j.pos);
    let o = view.overview(map);
    if all {
        return o.roads.iter().map(|r| r.road.node).collect();
    }
    o.junctions.iter().filter(|j| changed(j)).flat_map(|j| &j.arms).map(|a| o.roads[a.road].road.node).collect()
}

fn footer(ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, map: &mut MapDocument, node: Option<NodeId>, theme: &Theme) {
    let waiting = view.overview(map).pending.clone();
    let mut apply = t!("Terrain, foliage and ground change only with “Generate”.").to_string();
    if let Some(text) = view.pending_text(map) {
        let button = if waiting.len() == 1 && node == Some(waiting[0]) { t!("Generate") } else { t!("Generate all") };
        apply = t!("Apply with “{button}”.");
        ui.add(egui::Label::new(RichText::new(format!("{} {text}", icons::WARNING)).color(theme.accent_text()).strong()).truncate())
            .on_hover_text(t!("Carriageway and lines are already in the map. Heights, foliage and ground texture change only when generating."));
    }
    st.status.show_in_footer(ui, theme, &apply);
    ui.horizontal(|ui| {
        ui.checkbox(&mut view.live, t!("Live preview")).on_hover_text(t!("Carriageway, lines and traffic follow every change immediately. The terrain is shown the way “Generate” would shape it, but it changes in the map only then."));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = |text: &str| egui::Button::new(text).min_size(vec2(FOOTER_BUTTON, 0.0));
            let one = ui
                .add_enabled(node.is_some(), theme.primary_button(t!("Generate")).min_size(vec2(FOOTER_BUTTON, 0.0)))
                .on_hover_text(t!("Create the chosen road and its junctions along its spline and adjust the terrain. A moved road jumps back; if it is somewhere else in the scenegraph, it stays and a new one is created."))
                .on_disabled_hover_text(t!("Choose a road first"));
            let any = !view.overview(map).roads.is_empty();
            let all = ui.add_enabled(any, button(t!("Generate all")));
            let targets = if one.clicked() { Some(node.map(|n| vec![n])) } else { all.clicked().then_some(None) };
            if let Some(t) = targets {
                match map.generate_roads(t.as_deref(), true) {
                    Ok(r) => {
                        let mut text = t!("{} road(s), {} junction(s), {} traffic spline(s) created", r.roads, r.junctions, r.traffic);
                        for n in &r.notes {
                            text.push_str(&format!(" · {n}"));
                        }
                        st.status.ok(text);
                    }
                    Err(e) => st.status.fail(t!("Generate: {e}")),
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
    group(ui, theme, t!("Roads"), |ui| {
        if rows.is_empty() {
            hint(ui, t!("No roads yet. “Draw” sets the spline, the road is created from it."));
        }
        egui::ScrollArea::vertical().id_salt("roads").max_height(132.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (n, name, info) in &rows {
                let (rect, resp) = widgets::list_row(ui, 22.0, node == Some(*n), egui::Color32::TRANSPARENT, theme);
                let font = egui::TextStyle::Body.resolve(ui.style());
                let painter = ui.painter().with_clip_rect(rect);
                painter.text(rect.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, name, font.clone(), theme.text.c());
                painter.text(rect.right_center() - vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, info, font, theme.text_weak.c());
                let resp = resp.on_hover_text(t!("Click: choose · double-click: fly to"));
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
            let r = ui.add(egui::Button::new(t!("{} Draw", icons::PENCIL_SIMPLE_LINE)).selected(drawing).min_size(size));
            if r.on_hover_text(t!("New road: click points on the terrain. It takes over the settings of the chosen road, which can be changed under “Carriageway (next road)”. The point snaps to existing roads, which creates a junction.")).clicked() {
                if drawing { view.draw = None } else { view.start_draw(&mut o.map) }
            }
            let r = ui.add_enabled(node.is_some(), egui::Button::new(t!("{} Extend", icons::ARROW_LINE_RIGHT)).selected(extending).min_size(size));
            r.context_menu(|ui| {
                if ui.button(t!("Extend at the start")).clicked() {
                    view.draw = node.map(|n| RoadDraw { extend: Some((n, true)), ..Default::default() });
                    ui.close();
                }
            });
            if r.on_hover_text(t!("Append more points to the end of the spline. Right-click: at the start.")).clicked() {
                view.draw = node.filter(|_| !extending).map(|n| RoadDraw { extend: Some((n, false)), ..Default::default() });
            }
            let r = ui.add_enabled(node.is_some(), egui::Button::new(t!("{} Delete", icons::TRASH)).min_size(size));
            if r.on_hover_text(t!("Delete spline and generated road. The terrain stays as it is.")).clicked() {
                if let Some(n) = node {
                    delete(st, view, &mut o.map, n);
                }
            }
        });
        if view.draw.is_some() {
            hint(ui, &t!("Click: point · on the first point: closed circuit · double-click or {}: finish · {}: remove last point · {}: cancel · Shift: do not snap",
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
    view.edit(map, t!("Delete road"), false, &near, |m| m.delete_road(n));
    view.section = None;
    if view.note.is_none() {
        st.status.ok(t!("Road “{name}” deleted"));
    }
}

fn road_group(ui: &mut egui::Ui, st: &mut RoadToolkitState, o: &OpenMap, r: &mut Road, net: &mut Network, existing: bool, theme: &Theme) {
    group(ui, theme, if existing { t!("Carriageway") } else { t!("Carriageway (next road)") }, |ui| {
        let (mut kind, mut lanes) = (r.kind, r.lanes);
        choice(ui, true, t!("Road type"), t!("Sets usual width, surface, lines and speed. At junctions the higher road type runs through."), &mut kind, &RoadKind::ALL, RoadKind::label);
        choice(ui, true, t!("Lanes"), t!("Two lanes: one traffic spline per direction. One lane: both directions share the center."), &mut lanes, &[1, 2], |n| if n == 1 { t!("One lane") } else { t!("Two lanes") });
        if (kind, lanes) != (r.kind, r.lanes) {
            let p = Road::preset(kind, lanes);
            *r = Road { id: r.id, sections: std::mem::take(&mut r.sections), ground: r.ground.clone(), wear: r.wear.clone(), traffic: if r.kind == RoadKind::Track { p.traffic } else { r.traffic && kind != RoadKind::Track }, one_way: r.one_way, ..p };
        }
        number(ui, true, t!("Width (m)"), t!("Carriageway width without turning lanes and islands."), &mut r.width, 0.02, 1.5..=40.0);
        form_row(ui, LABEL, t!("Surface##road"), t!("Included surfaces from the base game or your own."), |ui| {
            st.surfaces.row_ui(ui, &o.map, net, &mut r.surface, theme);
        });
        ui.checkbox(&mut r.one_way, t!("One-way road (in spline direction)"));
    });
}

fn lines_group(ui: &mut egui::Ui, r: &mut Road, theme: &Theme) {
    group(ui, theme, t!("Lines"), |ui| {
        let on = r.kind != RoadKind::Track;
        let l = &mut r.lines;
        choice(ui, on, t!("Left edge"), t!("Left in the direction of the spline (S → E)."), &mut l.left, &LineStyle::ALL, LineStyle::label);
        choice(ui, on, t!("Right edge"), t!("Right in the direction of the spline (S → E)."), &mut l.right, &LineStyle::ALL, LineStyle::label);
        choice(ui, on, t!("Center, left half"), t!("Both halves set: double line, e.g. solid on the left and dashed on the right. Only one: a line exactly in the center."), &mut l.centre_left, &LineStyle::ALL, LineStyle::label);
        choice(ui, on, t!("Center, right half"), t!("Both halves set: double line. Only one: a line exactly in the center."), &mut l.centre_right, &LineStyle::ALL, LineStyle::label);
        let any = on && [l.left, l.right, l.centre_left, l.centre_right].iter().any(|s| *s != LineStyle::None);
        let dashed = on && [l.left, l.right, l.centre_left, l.centre_right].contains(&LineStyle::Dashed);
        number(ui, any, t!("Line width (m)"), "", &mut l.width, 0.005, 0.05..=1.0);
        number(ui, on && (l.left != LineStyle::None || l.right != LineStyle::None), t!("Edge distance (m)"), t!("Distance of the edge line from the edge of the carriageway."), &mut l.inset, 0.01, 0.0..=3.0);
        number(ui, dashed, t!("Dash (m)"), t!("Length of a dash. Usual outside towns: 4 m dash, 8 m gap."), &mut l.dash, 0.05, 0.5..=30.0);
        number(ui, dashed, t!("Gap (m)"), "", &mut l.gap, 0.05, 0.5..=50.0);
        ui.add_enabled(on && (l.centre_left != LineStyle::None || l.centre_right != LineStyle::None), egui::Checkbox::new(&mut l.yellow_centre, t!("Yellow center line")));
    });
}

fn sections_group(ui: &mut egui::Ui, st: &mut RoadToolkitState, view: &mut RoadViewState, o: &mut OpenMap, node: NodeId, r: &mut Road, net: &mut Network, theme: &Theme) {
    let path = view.overview(&o.map).roads.iter().find(|x| x.road.node == node).and_then(|x| x.axis.as_ref().map(|a| a.0.clone()));
    let Some(path) = path else { return };
    view.section = view.section.filter(|&i| i < r.sections.len());
    group(ui, theme, t!("Sections"), |ui| {
        let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
        for pair in [
            [(SectionKind::sidewalk(), icons::PERSON_SIMPLE_WALK), (SectionKind::guardrail(), icons::BARRICADE)],
            [(SectionKind::posts(), icons::MAP_PIN_LINE), (SectionKind::island(), icons::ARROWS_OUT_LINE_HORIZONTAL)],
        ] {
            ui.horizontal(|ui| {
                for (kind, icon) in pair {
                    let b = ui.add_sized([half, ui.spacing().interact_size.y], egui::Button::new(format!("{icon} {}", kind.label())));
                    if b.on_hover_text(t!("Add {}. Then drag the ends in the viewport to set where the section begins and ends.", kind.label())).clicked() {
                        add_section(st, view, o, r, &path, kind);
                    }
                }
            });
        }
        if r.sections.is_empty() {
            hint(ui, t!("Add sidewalk, guard rail, delineators or traffic island for a section."));
        }
        let mut remove = None;
        for (i, x) in r.sections.iter().enumerate() {
            let (rect, resp) = widgets::list_row(ui, 22.0, view.section == Some(i), egui::Color32::TRANSPARENT, theme);
            let font = egui::TextStyle::Body.resolve(ui.style());
            let painter = ui.painter().with_clip_rect(rect);
            painter.circle_filled(rect.left_center() + vec2(11.0, 0.0), 4.5, section_color(&x.kind));
            painter.text(rect.left_center() + vec2(24.0, 0.0), egui::Align2::LEFT_CENTER, x.kind.label(), font.clone(), theme.text.c());
            let side = if matches!(x.kind, SectionKind::Island { .. }) { t!("Center##position") } else { x.side.label() };
            let info = format!("{side} · {:.0} – {:.0} m", path.s_at(x.from), path.s_at(x.to));
            painter.text(rect.right_center() - vec2(30.0, 0.0), egui::Align2::RIGHT_CENTER, info, font, theme.text_weak.c());
            let bin = egui::Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), vec2(20.0, 18.0));
            let x = ui.interact(bin, ui.id().with(("remove", i)), egui::Sense::click()).on_hover_text(t!("Remove section"));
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
    let dir = map.path().and_then(Path::parent).ok_or(t!("Delineator: the map must be saved first because the model is copied into its folder"))?;
    let prefab = road_models::prefab_dir().ok_or(t!("Delineator: no included model found. Please choose your own below"))?;
    if map.path_config().is_protected(&dir.join("roads")) {
        return Err(t!("Delineator: nothing is copied into base game folders").into());
    }
    road_models::install(&prefab, dir, kind).map_err(|e| t!("Delineator: {e}"))
}

fn section_form(ui: &mut egui::Ui, st: &mut RoadToolkitState, o: &mut OpenMap, (index, x): (usize, &mut Section), net: &mut Network, path: &scene::roads::Path, theme: &Theme) {
    let island = matches!(x.kind, SectionKind::Island { .. });
    choice(ui, !island, t!("Side"), t!("In the direction of the spline (S → E)."), &mut x.side, &Side::ALL, Side::label);
    let (mut from, mut to) = (path.s_at(x.from), path.s_at(x.to));
    let old = (from, to);
    number(ui, true, t!("Start (m)"), t!("Can also be dragged in the viewport: point at the start of the colored strip."), &mut from, 0.2, 0.0..=path.len());
    number(ui, true, t!("End (m)"), t!("Can also be dragged in the viewport. Drag the strip itself to move the whole section."), &mut to, 0.2, 0.0..=path.len());
    if from != old.0 {
        x.from = path.t_at(from.min(to - 2.0).max(0.0));
    }
    if to != old.1 {
        x.to = path.t_at(to.max(from + 2.0).min(path.len()));
    }
    match &mut x.kind {
        SectionKind::Sidewalk { width, height, paving } => {
            number(ui, true, t!("Width (m)"), "", width, 0.02, 0.3..=15.0);
            number(ui, true, t!("Curb height (m)"), t!("The sidewalk lowers at free ends. Whether it runs around junction corners is set at the junction."), height, 0.005, 0.02..=0.5);
            paving_row(ui, st, o, net, paving, PavingUse::Section(index), theme);
        }
        SectionKind::Guardrail { offset, model, length, turn, shift } => {
            number(ui, true, t!("Distance (m)"), t!("Distance from the edge of the carriageway."), offset, 0.02, 0.0..=10.0);
            let picked = model_row(ui, st, &o.map, model, t!("Generated guard rail"), theme);
            if let Some(file) = picked {
                match scene::roads::guardrail_model(&file, o.map.path_config()) {
                    Ok((l, t, s)) => (*length, *turn, *shift) = (l, t, s),
                    Err(e) => st.status.fail(t!("Guard rail model: {e}")),
                }
            }
            let own = !model.is_empty();
            number(ui, own, t!("Element length (m)"), t!("Distance at which the model repeats. Measured from the model."), length, 0.01, 0.2..=100.0);
            number(ui, own, t!("Rotation (°)"), t!("Rotates each element in case the model is built the other way round."), turn, 1.0, -360.0..=360.0);
        }
        SectionKind::Posts { offset, spacing, closer_in_curves, model } => {
            number(ui, true, t!("Distance (m)"), t!("Distance from the edge of the carriageway."), offset, 0.02, 0.0..=10.0);
            number(ui, true, t!("Post spacing (m)"), t!("50 m is usual on straight sections."), spacing, 0.5, 1.0..=500.0);
            ui.checkbox(closer_in_curves, t!("Closer together in curves")).on_hover_text(t!("The tighter the radius, the smaller the spacing (30 m to 5 m)."));
            model_row(ui, st, &o.map, model, t!("No model"), theme);
            let ours = Reflector::of(model);
            form_row(ui, LABEL, t!("Reflector"), t!("Only for the included delineator."), |ui| {
                let mut pick = None;
                ui.add_enabled_ui(road_models::prefab_dir().is_some(), |ui| {
                    let text = ours.map_or(t!("Own model"), Reflector::label);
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
                hint(ui, i18n::tr(road_models::CREDIT));
            }
        }
        SectionKind::Island { width, taper, raised, paving } => {
            number(ui, true, t!("Width (m)"), t!("The carriageway gets wider by this much so the lanes keep their width."), width, 0.02, 0.5..=30.0);
            number(ui, true, t!("Taper (m)"), t!("Length over which the carriageway widens at both ends."), taper, 0.2, 0.0..=200.0);
            ui.checkbox(raised, t!("Raised with curb")).on_hover_text(t!("Off: painted hatched area."));
            ui.add_enabled_ui(*raised, |ui| paving_row(ui, st, o, net, paving, PavingUse::Section(index), theme));
        }
    }
}

fn paving_row(ui: &mut egui::Ui, st: &mut RoadToolkitState, o: &OpenMap, net: &mut Network, paving: &mut String, target: PavingUse, theme: &Theme) {
    // Namen der ersten Fassung
    let mut name = net.paving(paving).name;
    let old = name.clone();
    form_row(ui, LABEL, t!("Paving"), t!("Included or from your own texture."), |ui| {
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
    form_row(ui, LABEL, t!("Model"), t!("Own i3d instead of the default, e.g. for a US map."), |ui| {
        let mut out = None;
        let h = ui.spacing().interact_size.y;
        let name = if model.is_empty() { none } else { model.rsplit('/').next().unwrap_or(model) };
        let w = ui.available_width() - 2.0 * (34.0 + ui.spacing().item_spacing.x);
        let label = egui::Label::new(RichText::new(name).color(if model.is_empty() { theme.text_weak.c() } else { theme.text.c() })).truncate();
        ui.add_sized([w, h], label).on_hover_text(if model.is_empty() { none } else { model.as_str() });
        if ui.add_sized([34.0, h], egui::Button::new(icons::FOLDER_OPEN)).on_hover_text(t!("Choose i3d")).clicked() {
            let mut d = crate::file_dialog::FileDialog::new().add_filter("i3d", &["i3d"]).set_title(t!("Choose model"));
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
    group(ui, theme, t!("Junction"), |ui| {
        if list.is_empty() && all {
            hint(ui, t!("The chosen road has no junction."));
            return;
        }
        if list.is_empty() {
            hint(ui, t!("Junctions are created where a road end lies on another road or two roads cross."));
            return;
        }
        let title = |j: &scene::roads::JunctionInfo| {
            let mut roads: Vec<&str> = j.arms.iter().map(|a| names[a.road].as_str()).collect();
            roads.dedup();
            roads.sort();
            roads.dedup();
            format!("{} {}", j.label(), roads.join(" / "))
        };
        form_row(ui, LABEL, t!("Selection"), t!("Or click the yellow point in the viewport."), |ui| {
            egui::ComboBox::from_id_salt("junction").width(ui.available_width()).truncate().selected_text(current.map_or(t!("Choose junction").into(), title)).show_ui(ui, |ui| {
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
        choice(ui, true, t!("Design"), t!("Whether T or X follows from the roads; any angle is possible."), &mut s.kind, &[JunctionKind::Crossing, JunctionKind::Roundabout], |k| match k {
            JunctionKind::Crossing => t!("Junction / side road"),
            JunctionKind::Roundabout => t!("Roundabout"),
        });
        let ring = s.kind == JunctionKind::Roundabout;
        choice(ui, !ring, t!("Right of way"), t!("Determines the yield lines of the minor approaches."), &mut s.control, &Control::ALL, Control::label);
        number(ui, true, t!("Corner radius (m)"), t!("Larger for combines and trailers."), &mut s.radius, 0.1, 0.5..=40.0);
        number(ui, ring, t!("Outer radius (m)"), "", &mut s.ring_radius, 0.1, 8.0..=80.0);
        number(ui, ring, t!("Ring width (m)"), "", &mut s.ring_width, 0.05, 3.0..=20.0);
        let (core, own) = (s.core.clone(), t!("Like the main road"));
        form_row(ui, LABEL, t!("Junction surface"), t!("Its own surface makes the junction look rebuilt while the roads stay old."), |ui| {
            ui.add_enabled_ui(!ring, |ui| {
                egui::ComboBox::from_id_salt("core").width(ui.available_width()).truncate().height(360.0).selected_text(if core.is_empty() { own } else { surface_label(&core) }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.core, String::new(), own);
                    for x in net.surfaces.iter().cloned().chain(scene::roads::builtin_surfaces()) {
                        ui.selectable_value(&mut s.core, x.name.clone(), surface_label(&x.name));
                    }
                });
            });
        });
        choice(ui, true, t!("Surface in curves"), t!("Automatic: from a corner radius of 14 m the asphalt follows the curve, below that it runs straight on. Dirt and gravel always follow the curve."), &mut s.flow, &Flow::ALL, Flow::label);
        // Belag je Zufahrt, dazu ob er sich von dem der Kreuzung unterscheidet und ob er lose ist
        let roads = map.roads();
        let surfaces: Vec<_> = j.arms.iter().map(|a| roads.get(a.road).map(|r| net.road_surface(&r.road)).unwrap_or_default()).collect();
        let main = j.arms.iter().position(|a| a.through).unwrap_or(0);
        let core = if s.core.is_empty() || ring { surfaces[main].clone() } else { net.surface(&s.core) };
        ui.label(RichText::new(t!("Own surface of the approach (seam, start, transition)")).strong());
        for (i, a) in j.arms.iter().enumerate() {
            let mut arm = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            let changes = surfaces[i].name != core.name || !a.through || !s.core.is_empty();
            form_row(ui, LABEL, &format!("{}  {}", arm_letter(i), names[a.road]), t!("The letter is shown at the approach in the viewport."), |ui| {
                ui.add_enabled_ui(changes, |ui| {
                    let none = t!("The through road has the same surface as the junction here");
                    ui.add(egui::Checkbox::without_text(&mut arm.seam)).on_hover_text(t!("Bitumen seam at the change of surface.")).on_disabled_hover_text(none);
                    let half = vec2((ui.available_width() - ui.spacing().item_spacing.x) * 0.5, ui.spacing().interact_size.y);
                    ui.add_sized(half, egui::DragValue::new(&mut arm.cut).speed(0.05).range(-6.0..=45.0).max_decimals(1).suffix(" m")).on_hover_text(t!("Where the surface of this road starts. 0 = at the edge of the junction, negative = only inside the main road.")).on_disabled_hover_text(none);
                    ui.add_sized(half, egui::DragValue::new(&mut arm.soft).speed(0.05).range(0.0..=10.0).max_decimals(1).suffix(" m")).on_hover_text(t!("Width of the transition. 0 = hard cut like with a saw.")).on_disabled_hover_text(none);
                });
            });
            if arm != before {
                s.set_arm(arm);
            }
        }
        for (i, a) in j.arms.iter().enumerate().filter(|(i, a)| !a.through && surfaces[*i].loose && !core.loose) {
            let mut arm = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            ui.checkbox(&mut arm.line, t!("{}: edge line runs on under the dirt", arm_letter(i)))
                .on_hover_text(t!("The solid edge line of the main road continues past the dirt track and is covered by its dirt. Off: the line ends before it."));
            if arm != before {
                s.set_arm(arm);
            }
        }
        ui.label(RichText::new(t!("Own corner radius (0 = like the junction)")).strong());
        for (i, a) in j.arms.iter().enumerate().filter(|(_, a)| !a.through) {
            let mut arm = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            number(ui, true, &format!("{}  {}", arm_letter(i), names[a.road]), t!("Both corners of this side road, in meters."), &mut arm.radius, 0.1, 0.0..=40.0);
            if arm != before {
                s.set_arm(arm);
            }
        }
        ui.label(RichText::new(t!("Turning lanes")).strong());
        for (i, a) in j.arms.iter().enumerate() {
            let mut arm: ArmSettings = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            let two = map.roads().get(a.road).is_some_and(|r| r.road.lanes >= 2 && !r.road.one_way);
            form_row(ui, LABEL, &format!("{}  {}", arm_letter(i), names[a.road]), t!("The letter is shown at the approach in the viewport."), |ui| {
                let tick = |ui: &mut egui::Ui, turn: Turn, on: &mut bool, text: &str| {
                    let possible = !ring && two && j.has_turn(i, turn);
                    ui.add_enabled(possible, egui::Checkbox::new(on, text)).on_disabled_hover_text(if ring {
                        t!("There are no turning lanes in a roundabout")
                    } else if !two {
                        t!("Only on roads with two lanes")
                    } else {
                        t!("No road leaves in this direction")
                    });
                };
                tick(ui, Turn::Left, &mut arm.left, t!("Left"));
                tick(ui, Turn::Right, &mut arm.right, t!("Right"));
                let on = !ring && two && (arm.left || arm.right);
                ui.add_enabled_ui(on, |ui| ui.add_sized(width(ui), egui::DragValue::new(&mut arm.length).speed(0.2).range(5.0..=300.0).max_decimals(0).suffix(" m"))).inner.on_hover_text(t!("Length of the turning lane without taper."));
            });
            if arm != before {
                s.set_arm(arm);
            }
        }
        let lanes = !ring && s.arms.iter().any(|a| a.left || a.right);
        number(ui, lanes, t!("Lane width (m)"), t!("Width of the turning lanes. 0 = like the lanes of the road."), &mut s.lane_width, 0.02, 0.0..=8.0);
        number(ui, lanes, t!("Taper (m)"), t!("The carriageway widens over this length."), &mut s.taper, 0.2, 2.0..=100.0);
        ui.add_enabled(lanes, egui::Checkbox::new(&mut s.arrows, t!("Direction arrows")));
        let through = |i: usize| map.roads().get(j.arms[i].road).is_some_and(|r| r.road.lines.left != LineStyle::None || r.road.lines.right != LineStyle::None) && j.arms[i].through;
        let lined = ring || (0..j.arms.len()).any(through);
        ui.add_enabled(lined, egui::Checkbox::new(&mut s.guide, t!("Dashed edge line across the side road")))
            .on_hover_text(t!("Broad dashes along the edge of the through road. With them the minor approaches need no yield line; a stop line stays."))
            .on_disabled_hover_text(t!("The through road needs an edge line for this"));
        ui.label(RichText::new(t!("Crosswalk (width, distance)")).strong());
        for (i, a) in j.arms.iter().enumerate() {
            let mut arm = s.arm(a.road_id, a.out > 0.0);
            let before = arm;
            form_row(ui, LABEL, &format!("{}  {}", arm_letter(i), names[a.road]), t!("The letter is shown at the approach in the viewport."), |ui| {
                ui.add(egui::Checkbox::without_text(&mut arm.zebra)).on_hover_text(t!("Sidewalks lower at the crossing. If there is no space before the next junction, the crosswalk is omitted."));
                let half = egui::vec2((ui.available_width() - ui.spacing().item_spacing.x) * 0.5, ui.spacing().interact_size.y);
                ui.add_enabled_ui(arm.zebra, |ui| {
                    ui.add_sized(half, egui::DragValue::new(&mut arm.zebra_width).speed(0.05).range(1.0..=12.0).max_decimals(1).suffix(" m")).on_hover_text(t!("Width in driving direction, 3 to 4 m is usual."));
                    ui.add_sized(half, egui::DragValue::new(&mut arm.zebra_gap).speed(0.05).range(0.0..=50.0).max_decimals(1).suffix(" m")).on_hover_text(t!("Distance from the end of the corner curve."));
                });
            });
            if arm != before {
                s.set_arm(arm);
            }
        }
        ui.label(RichText::new(t!("Sidewalk")).strong());
        let none = t!("A sidewalk on one of the roads must reach the junction for this");
        let any = !j.corners.is_empty();
        ui.add_enabled(any, egui::Checkbox::new(&mut s.walk, t!("Continue around the corners"))).on_hover_text(t!("A sidewalk at this junction runs around the corner into the other road.")).on_disabled_hover_text(none);
        number(ui, any && s.walk, t!("Continue (m)"), t!("The sidewalk continues this far after the corner if the other road has none of its own there."), &mut s.walk_length, 0.1, 0.0..=200.0);
        if any {
            ui.horizontal_wrapped(|ui| {
                for c in &j.corners {
                    let same = |k: &[(u32, bool); 2]| *k == c.key || *k == [c.key[1], c.key[0]];
                    let mut on = !s.walk_off.iter().any(same);
                    let text = t!("Corner {}–{}", arm_letter(c.arms.0.min(c.arms.1)), arm_letter(c.arms.0.max(c.arms.1)));
                    if ui.add_enabled(s.walk, egui::Checkbox::new(&mut on, text)).on_hover_text(t!("The letters are shown at the approaches in the viewport.")).changed() {
                        s.walk_off.retain(|k| !same(k));
                        if !on {
                            s.walk_off.push(c.key);
                        }
                    }
                }
            });
        }
        if ring {
            ui.label(RichText::new(t!("Central island")).strong());
            choice(ui, true, t!("Area"), t!("“Free” leaves room for your own content: “Generate” changes neither terrain nor foliage and ground there, only at the edge the terrain meets the carriageway."), &mut s.island, &[CentreIsland::Paved, CentreIsland::Free], |k| match k {
                CentreIsland::Paved => t!("Paved"),
                CentreIsland::Free => t!("Free"),
            });
            let paved = s.island == CentreIsland::Paved;
            ui.add_enabled_ui(paved, |ui| paving_row(ui, st, o, net, &mut s.paving, PavingUse::Ring(s.pos), theme));
        }
        if s != old {
            net.set_junction(s);
        }
    });
}

fn wear_group(ui: &mut egui::Ui, r: &mut Road, net: &Network, theme: &Theme) {
    group(ui, theme, t!("Patches and cracks"), |ui| {
        let on = !net.road_surface(r).loose;
        let w = &mut r.wear;
        number(ui, on, t!("Patches##road"), t!("Repaired spots in the asphalt. 0 = none, 1 = one every 9 m."), &mut w.patches, 0.01, 0.0..=3.0);
        let patches = on && w.patches > 0.0;
        number(ui, patches, t!("Size"), t!("Scale of the patches."), &mut w.size, 0.01, 0.3..=3.0);
        number(ui, patches, t!("With seam (share)"), t!("Share of the patches with a dark bitumen seam, 0 to 1."), &mut w.seams, 0.01, 0.0..=1.0);
        number(ui, patches, t!("Age"), t!("0 = only fresh, dark patches. Towards 1 there are also old ones, closer to the color of the road and frayed at the edge."), &mut w.age, 0.01, 0.0..=1.0);
        number(ui, on, t!("Cracks"), t!("0 = none, 1 = one every 6 m."), &mut w.cracks, 0.01, 0.0..=3.0);
        let any = patches || on && w.cracks > 0.0;
        ui.add_enabled(any, egui::Checkbox::new(&mut w.over_lines, t!("Patches cover the lines"))).on_hover_text(t!("Off: the lines were painted anew after the repair."));
        if ui.add_enabled(any, egui::Button::new(t!("{} Other arrangement", icons::SHUFFLE))).on_hover_text(t!("Distributes patches and cracks anew.")).clicked() {
            w.seed = w.seed % 100_000 + 1;
        }
    });
}

fn blending_group(ui: &mut egui::Ui, net: &mut Network, theme: &Theme) {
    group(ui, theme, t!("Surface transitions (whole map)"), |ui| {
        let b = &mut net.blending;
        number(ui, true, t!("Texture section (m)"), t!("After this many meters the surface shows another random part of the texture, so it does not repeat visibly."), &mut b.section, 0.1, 6.0..=60.0);
        number(ui, true, t!("Blend (m)"), t!("Width of the transition where side roads with the same surface meet."), &mut b.width, 0.02, 0.2..=10.0);
        number(ui, true, t!("Irregularity"), t!("0 = straight transitions, higher = uneven like real dirt and asphalt."), &mut b.wobble, 0.01, 0.0..=2.0);
        number(ui, true, t!("Simplify mesh"), t!("0 = full grid. Higher = fewer triangles and coarser transitions."), &mut b.detail, 0.01, 0.0..=3.0);
    });
}

fn traffic_group(ui: &mut egui::Ui, r: &mut Road, theme: &Theme) {
    group(ui, theme, t!("AI traffic"), |ui| {
        ui.checkbox(&mut r.traffic, t!("Traffic on this road")).on_hover_text(t!("Creates lane splines under the TrafficSystem node because the game reads them only there. If the node is missing, it is created under gameplay."));
        number(ui, r.traffic, t!("Speed (km/h)"), t!("speedLimit of the traffic splines. Vehicles drive slower in junctions."), &mut r.speed, 0.5, 5.0..=200.0);
    });
}

fn ground_group(ui: &mut egui::Ui, o: &OpenMap, r: &mut Road, theme: &Theme) {
    group(ui, theme, t!("Terrain (when generating)"), |ui| {
        let g = &mut r.ground;
        ui.checkbox(&mut g.level, t!("Level across the road")).on_hover_text(t!("So the road does not tilt to the left or right. Is not reset if the road moves later."));
        ui.checkbox(&mut g.follow_terrain, t!("Height follows the terrain")).on_hover_text(t!("Off: the height comes exactly from the spline points (Shift+drag changes it), e.g. for an embankment."));
        number(ui, g.follow_terrain, t!("Smoothing lengthwise (m)"), t!("Larger = fewer bumps, but more earth movement."), &mut g.smoothing, 0.2, 0.0..=200.0);
        number(ui, g.level, t!("Flat margin (m)"), t!("Level strip next to carriageway and sidewalk."), &mut g.shoulder, 0.05, 0.0..=50.0);
        number(ui, g.level, t!("Embankment (m)"), t!("Width of the transition to the existing terrain."), &mut g.slope, 0.1, 0.0..=200.0);
        ui.checkbox(&mut g.clear_foliage, t!("Remove foliage"));
        number(ui, g.clear_foliage, t!("Foliage margin (m)"), t!("It is also removed this far next to the road."), &mut g.foliage_margin, 0.02, 0.0..=50.0);
        form_row(ui, LABEL, t!("Ground texture"), t!("Texture under the road. With concrete or asphalt there are no tire tracks."), |ui| {
            let text = if g.texture.is_empty() { t!("Do not change") } else { g.texture.as_str() }.to_string();
            egui::ComboBox::from_id_salt("ground").width(ui.available_width()).truncate().selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut g.texture, String::new(), t!("Do not change"));
                for t in o.map.terrain_layers().map(|l| l.ground_textures()).unwrap_or_default() {
                    ui.selectable_value(&mut g.texture, t.name.clone(), &t.name);
                }
            });
        });
        number(ui, !g.texture.is_empty(), t!("Texture margin (m)"), t!("The texture is also set this far next to the road."), &mut g.texture_margin, 0.02, 0.0..=50.0);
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
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 3600.0)));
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
            for name in ["Roads", "Carriageway", "Lines", "Sections", "Junction", "AI traffic", "Patches and cracks", "Surface transitions (whole map)", "Terrain (when generating)", "Generate"] {
                assert!(texts.iter().any(|t| t.0 == name), "{name} missing");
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
        assert!(y("Left-hand traffic") < y("Roads"));
        for name in ["Continue around the corners", "Continue (m)", "Corner ", "Crosswalk", "Dashed edge line"] {
            y(name);
        }
    }

    #[test]
    fn labels_share_one_left_edge() {
        let (texts, _) = show(420.0, None);
        let left: Vec<f32> = ["Road type", "Width (m)", "Line width (m)", "Design", "Speed (km/h)", "Embankment (m)"]
            .map(|l| texts.iter().find(|t| t.0 == l).unwrap_or_else(|| panic!("{l} fehlt")).1.left()).to_vec();
        assert!(left.iter().all(|x| (x - left[0]).abs() < 1.5), "{left:?}");
    }

    #[test]
    fn drawing_the_window_changes_nothing() {
        let (_, o) = show(420.0, Some(1));
        assert_eq!(o.map.undo_label(), Some("Create road"));
    }
}
