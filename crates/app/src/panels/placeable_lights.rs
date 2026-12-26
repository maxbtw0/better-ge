//! Abschnitt „Lichter“ im Placeable Toolkit: Lampen, Gruppen und Real Lights der Gebäude-XML, samt Anzeige der Lampen
//! im Viewport. Logik in `scene::placeable::lights`.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::egui::{self, Color32, Pos2, RichText, Stroke};
use egui_phosphor::regular as icons;
use render::glam::{Mat4, Vec3};
use scene::placeable::lights::{self, Lamp, LampModel, LampPose, LampType, LightGroup, Lights, RealLightSettings, SpotDirection, Switch, TOGGLE_SOUNDS};
use scene::{MapDocument, NodeId, SceneError};

use super::attributes::DragEvents;
use super::placeable_toolkit::node_link_w;
use super::widgets::{self, Message};
use super::{OpenMap, PanelRequest};
use crate::gizmo::View;
use crate::theme::Theme;

const LABEL_W: f32 = 110.0;
/// Mehr Dreiecke zeichnet die Anzeige der Lampen nicht.
const MAX_TRIANGLES: usize = 60_000;

pub struct LightsState {
    /// Lampen im Viewport zeigen.
    pub show: bool,
    lamp_type: String,
    /// Gruppe für neue Lampen und Real Lights (ab 1).
    group: usize,
    settings: RealLightSettings,
    /// Revision und Gruppe, zu denen `settings` zuletzt aus der Karte gelesen wurde.
    read: Option<(u64, usize)>,
    types: Option<Vec<LampType>>,
    models: RefCell<HashMap<String, Result<LampModel, String>>>,
    /// Lampen in Weltlage bis zur nächsten Änderung.
    placed: RefCell<Option<(u64, Vec<Placed>)>>,
    /// Textfelder, solange sie den Fokus haben.
    edits: HashMap<(NodeId, usize), String>,
}

struct Placed {
    node: NodeId,
    group: usize,
    pose: LampPose,
}

impl Default for LightsState {
    fn default() -> Self {
        Self {
            show: true,
            lamp_type: lights::DEFAULT_LAMP.into(),
            group: 1,
            settings: RealLightSettings::default(),
            read: None,
            types: None,
            models: Default::default(),
            placed: Default::default(),
            edits: HashMap::new(),
        }
    }
}

impl LightsState {
    /// Lampenmodell; beim ersten Mal geladen.
    fn with_model<T>(&self, map: &MapDocument, filename: &str, f: impl FnOnce(&Result<LampModel, String>) -> T) -> T {
        let mut models = self.models.borrow_mut();
        let model = models.entry(filename.to_string()).or_insert_with(|| LampModel::load(filename, &map.placeable_base(), map.path_config()).map_err(|e| e.to_string()));
        f(model)
    }

    /// Lichtquelle der Lampe relativ zu ihrem Node.
    fn light(&self, map: &MapDocument, lamp: &Lamp) -> Mat4 {
        self.with_model(map, &lamp.filename, |m| m.as_ref().map_or(Mat4::IDENTITY, |m| m.pose(&lamp.rotations).light))
    }

    /// Lampen als schattierte Flächen und ihre Leuchtrichtung.
    pub fn paint(&self, painter: &egui::Painter, o: &OpenMap, view: &View) {
        let Some(x) = o.map.placeable().filter(|_| self.show) else { return };
        let revision = o.map.revision();
        let mut placed = self.placed.borrow_mut();
        if placed.as_ref().is_none_or(|(r, _)| *r != revision) {
            let list = lights::lights(x.doc()).lamps.into_iter().filter_map(|l| {
                let node = x.node(&o.map, l.link.as_deref()?)?;
                let world = o.map.world_matrix(node)?;
                let mut pose = self.with_model(&o.map, &l.filename, |m| m.as_ref().map(|m| m.pose(&l.rotations)).unwrap_or_default());
                pose.triangles.iter_mut().flatten().for_each(|p| *p = world.transform_point3(*p));
                pose.light = world * pose.light;
                Some(Placed { node, group: l.group, pose })
            });
            *placed = Some((revision, list.collect()));
        }
        let Some((_, list)) = placed.as_ref() else { return };
        let project = |p: Vec3| view.project(p).map(|v| Pos2::new(v.x, v.y));
        let mut faces: Vec<(f32, [Pos2; 3], Color32)> = Vec::new();
        for lamp in list {
            let selected = o.map.selection.contains(lamp.node);
            for t in &lamp.pose.triangles {
                let normal = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                let center = (t[0] + t[1] + t[2]) / 3.0;
                if faces.len() >= MAX_TRIANGLES || normal.dot(view.eye - center) <= 0.0 {
                    continue;
                }
                let [Some(a), Some(b), Some(c)] = t.map(project) else { continue };
                let shade = 0.45 + 0.55 * normal.dot(Vec3::new(0.3, 0.8, 0.5).normalize()).abs();
                let base = if selected { [255.0, 190.0, 90.0] } else { [205.0, 205.0, 200.0] };
                let [r, g, b2] = base.map(|c| (c * shade) as u8);
                faces.push((center.distance_squared(view.eye), [a, b, c], Color32::from_rgb(r, g, b2)));
            }
        }
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut mesh = egui::Mesh::default();
        for (_, points, color) in faces {
            let first = mesh.vertices.len() as u32;
            points.into_iter().for_each(|p| mesh.colored_vertex(p, color));
            mesh.add_triangle(first, first + 1, first + 2);
        }
        painter.add(mesh);
        for lamp in list {
            let from = lamp.pose.light.w_axis.truncate();
            let to = from + self.settings.direction.world(&lamp.pose.light) * 0.8;
            if let (Some(a), Some(b)) = (project(from), project(to)) {
                let color = Color32::from_rgb(255, 225, 120);
                painter.line_segment([a, b], Stroke::new(if lamp.group == self.group { 2.0 } else { 1.0 }, color));
                painter.circle_filled(a, 2.5, color);
            }
        }
    }
}

/// Meldung nur bei einem Fehler; laufende Eingaben sollen sie nicht überschreiben.
fn check(msg: &mut Message, what: &str, r: Result<(), SceneError>) {
    if let Err(e) = r {
        msg.fail(format!("{what}: {e}"));
    }
}

fn selection(map: &MapDocument) -> Vec<NodeId> {
    let mut nodes = map.selection.nodes().to_vec();
    nodes.sort_by_key(|&n| map.scene_position(n));
    nodes
}

fn group_combo(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, current: usize, count: usize) -> Option<usize> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(id).width(90.0).selected_text(t!("Group {current}")).show_ui(ui, |ui| {
        for g in 1..=count.max(1) {
            if ui.selectable_label(g == current, t!("Group {g}")).clicked() && g != current {
                chosen = Some(g);
            }
        }
    });
    chosen
}

pub fn ui(ui: &mut egui::Ui, st: &mut LightsState, msg: &mut Message, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let Some(x) = o.map.placeable() else { return };
    let all = lights::lights(x.doc());
    let problems = lights::light_problems(&o.map, x);
    st.group = st.group.clamp(1, all.groups.len().max(1));
    ui.checkbox(&mut st.show, t!("Show lamps in the viewport")).on_hover_text(t!("The game attaches the lamps to their nodes only when loading, they are missing in the i3d"));
    for p in &problems {
        ui.add(egui::Label::new(RichText::new(format!("{} {p}", icons::WARNING)).color(theme.warn.c()).small()).truncate()).on_hover_text(p);
    }
    widgets::group(ui, theme, t!("Lamps"), |ui| lamps(ui, st, msg, o, &all, theme, requests));
    ui.add_space(4.0);
    widgets::group(ui, theme, t!("Groups"), |ui| groups(ui, st, msg, o, &all, theme, requests));
    ui.add_space(4.0);
    widgets::group(ui, theme, t!("Real Lights"), |ui| real_lights(ui, st, msg, o, &all, theme, requests));
}

fn lamps(ui: &mut egui::Ui, st: &mut LightsState, msg: &mut Message, o: &mut OpenMap, all: &Lights, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    let types = st.types.get_or_insert_with(|| lights::lamp_types(o.map.path_config()));
    widgets::form_row(ui, LABEL_W, t!("Lamp type"), t!("Lamp from $data/shared/assets/lights"), |ui| {
        let w = ui.available_width();
        egui::ComboBox::from_id_salt("lamp_type").width(w).truncate().height(360.0).selected_text(lights::lamp_label(&st.lamp_type)).show_ui(ui, |ui| {
            for (building, title) in [(true, t!("Building")), (false, t!("Vehicles"))] {
                ui.label(RichText::new(title).weak().small());
                for t in types.iter().filter(|t| t.building == building) {
                    ui.selectable_value(&mut st.lamp_type, t.filename.clone(), &t.label);
                }
            }
        });
    });
    widgets::form_row(ui, LABEL_W, t!("Group##noun"), t!("All lamps of a group switch together"), |ui| {
        if let Some(g) = group_combo(ui, "lamp_group", st.group, all.groups.len()) {
            st.group = g;
        }
    });
    let nodes = selection(&o.map);
    let add = ui
        .add_enabled(!nodes.is_empty(), egui::Button::new(t!("{} Lamps on selection ({})", icons::PLUS, nodes.len())))
        .on_hover_text(t!("One lamp per selected node. Where one is already attached, only type and group change"))
        .on_disabled_hover_text(t!("First select the transform groups the lamps should be attached to"));
    if add.clicked() {
        let (file, group) = (st.lamp_type.clone(), st.group);
        let r = o.map.edit_placeable(t!("Add lamps"), |x, map| {
            if lights::lights(x.doc()).groups.is_empty() {
                x.add_light_group()?;
            }
            x.add_lamps(map, &nodes, &file, group)
        });
        msg.report(t!("Lamps"), r, |(new, changed)| t!("{new} new, {changed} changed"));
    }
    if all.lamps.is_empty() {
        ui.label(RichText::new(t!("No lamps yet.")).weak());
        return;
    }
    egui::ScrollArea::vertical().id_salt("lamps").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
        for l in &all.lamps {
            ui.horizontal(|ui| {
                if ui.small_button(icons::X).on_hover_text(t!("Remove lamp from the XML (the node stays)")).clicked() {
                    msg.report(t!("Lamp"), o.map.edit_placeable(t!("Remove lamp"), |x, _| x.remove(l.el)), |_| t!("removed").into());
                }
                let w = (ui.available_width() - 110.0) * 0.5;
                node_link_w(ui, o, l.link.as_deref().unwrap_or("–"), requests, w);
                if let Some(g) = group_combo(ui, ("lamp", l.el), l.group, all.groups.len()) {
                    msg.report(t!("Lamp"), o.map.edit_placeable(t!("Group of the lamp"), |x, _| x.set_light_group(l.el, g)), |_| t!("Group {g}"));
                }
                let error = st.with_model(&o.map, &l.filename, |m| m.as_ref().err().cloned());
                let label = lights::lamp_label(&l.filename);
                match error {
                    Some(e) => ui.add(egui::Label::new(RichText::new(format!("{} {label}", icons::WARNING)).color(theme.warn.c())).truncate()).on_hover_text(e),
                    None => ui.add(egui::Label::new(RichText::new(&label).weak()).truncate()).on_hover_text(&label),
                };
            });
        }
    });
    // Einstellungen der ersten ausgewählten Lampe gelten für alle ausgewählten desselben Typs
    let picked: Vec<&Lamp> = o.map.placeable().map_or_else(Vec::new, |x| {
        all.lamps.iter().filter(|l| l.link.as_deref().and_then(|r| x.node(&o.map, r)).is_some_and(|n| o.map.selection.contains(n))).collect()
    });
    let Some(first) = picked.first().copied() else {
        ui.label(RichText::new(t!("Color and rotation: click a lamp in the list.")).weak().small());
        return;
    };
    let same: Vec<NodeId> = picked.iter().filter(|l| l.filename == first.filename).map(|l| l.el).collect();
    ui.separator();
    ui.label(RichText::new(t!("{} lamp(s) selected", same.len())).weak());
    let mut color = |ev: DragEvents, c: Option<Vec3>| {
        ev.apply(&mut o.map, t!("Lamp color"), |m| check(msg, t!("Lamp color"), m.edit_placeable(t!("Lamp color"), |x, _| same.iter().try_for_each(|&l| x.set_lamp_color(l, c)))));
    };
    widgets::form_row(ui, LABEL_W, t!("Color"), t!("Unchecked, the lamp shines in its own color"), |ui| {
        let mut own = first.color.is_some();
        if ui.checkbox(&mut own, "").changed() {
            color(DragEvents { changed: true, ..Default::default() }, own.then_some(Vec3::ONE));
        }
        ui.add_enabled_ui(own, |ui| {
            let mut rgb = first.color.unwrap_or(Vec3::ONE).to_array();
            let r = egui::color_picker::color_edit_button_rgb(ui, &mut rgb);
            if r.changed() {
                color(DragEvents { changed: true, ..Default::default() }, Some(rgb.into()));
            }
        });
    });
    let turns = st.with_model(&o.map, &first.filename, |m| m.as_ref().map(LampModel::rotations).unwrap_or_default());
    for (name, factory) in turns {
        let set = first.rotations.iter().find(|(n, _)| *n == name).map(|(_, r)| *r);
        widgets::form_row(ui, LABEL_W, t!("Rotation °"), &t!("X, Y and Z of “{name}”: aims the movable part of the lamp"), |ui| {
            let mut v = set.unwrap_or(factory).to_array();
            let w = (ui.available_width() - 40.0) / 3.0 - ui.spacing().item_spacing.x;
            for (i, axis) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                let r = ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(&mut v[i]).prefix(axis).range(-180.0..=180.0).speed(0.5).max_decimals(1));
                DragEvents::of(&r).apply(&mut o.map, t!("Rotate lamp"), |m| {
                    check(msg, t!("Rotate lamp"), m.edit_placeable(t!("Rotate lamp"), |x, _| same.iter().try_for_each(|&l| x.set_lamp_rotation(l, &name, Some(v.into())))));
                });
            }
            if ui.add_enabled(set.is_some(), egui::Button::new(icons::ARROW_COUNTER_CLOCKWISE).small()).on_hover_text(t!("As defined in the lamp")).clicked() {
                check(msg, t!("Rotate lamp"), o.map.edit_placeable(t!("Rotate lamp"), |x, _| same.iter().try_for_each(|&l| x.set_lamp_rotation(l, &name, None))));
            }
        });
    }
}

fn groups(ui: &mut egui::Ui, st: &mut LightsState, msg: &mut Message, o: &mut OpenMap, all: &Lights, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    for (i, g) in all.groups.iter().enumerate() {
        let number = i + 1;
        let lamps = all.lamps.iter().filter(|l| l.group == number).count();
        ui.push_id(g.el, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Group {number}")).strong());
                ui.label(RichText::new(t!("{lamps} lamp(s)")).weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui.small_button(RichText::new(icons::TRASH).color(theme.error.c()));
                    if r.on_hover_text(t!("Remove the group with its lamps and real lights from the XML (nodes stay)")).clicked() {
                        msg.report(t!("Group##noun"), o.map.edit_placeable(t!("Remove light group"), |x, _| x.remove_light_group(number)), |_| t!("{number} removed"));
                    }
                });
            });
            group(ui, st, msg, o, g, requests);
        });
        ui.separator();
    }
    if ui.button(t!("{} Add group", icons::PLUS)).clicked() {
        let r = o.map.edit_placeable(t!("Add light group"), |x, _| x.add_light_group());
        if let Ok(n) = r {
            st.group = n;
        }
        msg.report(t!("Group##noun"), r, |n| t!("{n} created"));
    }
}

fn group(ui: &mut egui::Ui, st: &mut LightsState, msg: &mut Message, o: &mut OpenMap, g: &LightGroup, requests: &mut Vec<PanelRequest>) {
    widgets::form_row(ui, LABEL_W, t!("Switching"), t!("What turns the lights of this group on and off"), |ui| {
        let w = ui.available_width();
        egui::ComboBox::from_id_salt("switch").width(w).selected_text(g.switch.label()).show_ui(ui, |ui| {
            for s in Switch::ALL {
                if ui.selectable_label(g.switch == s, s.label()).clicked() && s != g.switch {
                    check(msg, t!("Switching"), o.map.edit_placeable(t!("Switching of the lights"), |x, _| x.set_light_switch(g.el, s)));
                }
            }
        });
    });
    let one = match o.map.selection.nodes() {
        [n] => Some(*n),
        _ => None,
    };
    let manual = g.switch == Switch::Trigger;
    ui.add_enabled_ui(manual, |ui| {
        widgets::form_row(ui, LABEL_W, t!("Trigger"), t!("Area in which the player switches the light"), |ui| {
            let pick = ui.add_enabled(one.is_some(), egui::Button::new(t!("From selection")).small()).on_disabled_hover_text(t!("Select exactly one trigger"));
            if pick.clicked() {
                msg.report(t!("Trigger"), o.map.edit_placeable(t!("Light switch"), |x, map| x.set_light_trigger(map, g.el, one)), |_| t!("set##done").into());
            }
            let new = ui
                .add_enabled(one.is_some(), egui::Button::new(t!("New")).small())
                .on_hover_text(t!("Create a trigger cube (2 m) at the selected node, then adjust it with the gizmo"))
                .on_disabled_hover_text(t!("Select the node where the switch should be, e.g. next to the door"));
            if new.clicked() {
                if let Some(at) = one {
                    msg.report(t!("Trigger"), o.map.create_light_trigger(g.el, at), |_| t!("created and selected").into());
                }
            }
            match &g.trigger {
                Some(t) => node_link_w(ui, o, t, requests, f32::INFINITY),
                None => {
                    ui.label(RichText::new(t!("none##trigger")).weak());
                }
            }
        });
        widgets::form_row(ui, LABEL_W, t!("Sound"), t!("Click sound when switching (soundTemplate)"), |ui| {
            let w = ui.available_width();
            egui::ComboBox::from_id_salt("sound").width(w).selected_text(g.sound.as_deref().unwrap_or(t!("None"))).show_ui(ui, |ui| {
                for s in std::iter::once(None).chain(TOGGLE_SOUNDS.into_iter().map(Some)) {
                    if ui.selectable_label(g.sound.as_deref() == s, s.unwrap_or(t!("None"))).clicked() {
                        check(msg, t!("Sound"), o.map.edit_placeable(t!("Switch sound"), |x, _| x.set_light_sound(g.el, s)));
                    }
                }
            });
        });
    });
    ui.add_enabled_ui(g.switch == Switch::Time, |ui| {
        widgets::form_row(ui, LABEL_W, t!("On / off at"), t!("Times in the game, e.g. 17:30"), |ui| {
            for (i, name) in ["activateTime", "deactivateTime"].into_iter().enumerate() {
                let current = g.times[i].clone().unwrap_or_default();
                let mut text = st.edits.get(&(g.el, i)).cloned().unwrap_or_else(|| current.clone());
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(60.0));
                if r.has_focus() {
                    st.edits.insert((g.el, i), text.clone());
                }
                if r.lost_focus() {
                    st.edits.remove(&(g.el, i));
                    if text.trim() != current {
                        if lights::valid_time(&text) {
                            check(msg, t!("Time of day"), o.map.edit_placeable(t!("Time of the lights"), |x, _| x.set_attr(g.el, name, Some(text.trim()))));
                        } else {
                            msg.fail(t!("Time “{}” is invalid, expected e.g. 17:30", text.trim()));
                        }
                    }
                }
            }
        });
    });
}

fn real_lights(ui: &mut egui::Ui, st: &mut LightsState, msg: &mut Message, o: &mut OpenMap, all: &Lights, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    widgets::form_row(ui, LABEL_W, t!("Group##noun"), t!("For the lamps of this group"), |ui| {
        if let Some(g) = group_combo(ui, "real_group", st.group, all.groups.len()) {
            st.group = g;
        }
    });
    let now = (o.map.revision(), st.group);
    if st.read != Some(now) {
        st.read = Some(now);
        o.map.read_real_lights(st.group, &mut st.settings);
    }
    let mut s = st.settings;
    let mut events = DragEvents::default();
    let mut merge = |r: &egui::Response| {
        let e = DragEvents::of(r);
        events = DragEvents { started: events.started | e.started, changed: events.changed | e.changed, stopped: events.stopped | e.stopped };
    };
    let number = |ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, speed: f32| {
        ui.add_sized([ui.available_width(), ui.spacing().interact_size.y], egui::DragValue::new(v).range(range).speed(speed).max_decimals(2))
    };
    let mut direction = s.direction;
    widgets::form_row(ui, LABEL_W, t!("Direction"), t!("Where the spots point"), |ui| {
        let w = ui.available_width();
        egui::ComboBox::from_id_salt("direction").width(w).selected_text(direction.label()).show_ui(ui, |ui| {
            for d in SpotDirection::ALL {
                ui.selectable_value(&mut direction, d, d.label());
            }
        });
    });
    let turned = direction != s.direction;
    s.direction = direction;
    ui.label(RichText::new(t!("High light quality: spot at each lamp")).weak().small());
    widgets::form_row(ui, LABEL_W, t!("Color"), "", |ui| merge(&egui::color_picker::color_edit_button_rgb(ui, &mut s.high_color)));
    widgets::form_row(ui, LABEL_W, t!("Range (m)"), "", |ui| merge(&number(ui, &mut s.high_range, 0.5..=100.0, 0.1)));
    widgets::form_row(ui, LABEL_W, t!("Opening °"), t!("Angle of the light cone"), |ui| merge(&number(ui, &mut s.cone, 5.0..=175.0, 0.5)));
    let mut fill = s.fill.is_some();
    let filled = ui.checkbox(&mut fill, t!("Fill light")).on_hover_text(t!("Weak point light below each lamp so ceiling and walls do not stay black")).changed();
    if filled {
        s.fill = if fill { RealLightSettings::default().fill } else { None };
    }
    ui.label(RichText::new(t!("Low light quality: point light below each lamp")).weak().small());
    widgets::form_row(ui, LABEL_W, t!("Color"), "", |ui| merge(&egui::color_picker::color_edit_button_rgb(ui, &mut s.low_color)));
    widgets::form_row(ui, LABEL_W, t!("Range (m)"), "", |ui| merge(&number(ui, &mut s.low_range, 0.5..=100.0, 0.1)));
    widgets::form_row(ui, LABEL_W, t!("Below lamp (m)"), t!("Distance down from the lamp"), |ui| merge(&number(ui, &mut s.low_below, 0.0..=30.0, 0.05)));
    st.settings = s;
    let group = st.group;
    let has_lamps = all.lamps.iter().any(|l| l.group == group);
    // Schon erzeugte Lichter folgen den Einstellungen sofort
    let generated = has_lamps && all.real.iter().any(|r| r.group == group && r.high);
    if turned || filled {
        events.changed = true;
    }
    if generated {
        let st = &*st;
        events.apply(&mut o.map, t!("Adjust real lights"), |m| check(msg, t!("Real Lights"), generate(st, m, group, &s).map(|_| ())));
    }
    let b = ui
        .add_enabled(has_lamps, egui::Button::new(format!("{} {}", icons::LIGHTBULB, if generated { t!("Recreate real lights") } else { t!("Create real lights") })))
        .on_hover_text(t!("Creates the lights under realLightsHigh and realLightsLow and registers them. Own lights stay"))
        .on_disabled_hover_text(t!("The group has no lamps"));
    if b.clicked() {
        msg.report(t!("Real Lights"), generate(st, &mut o.map, group, &s), |r| {
            let other = if r.foreign > 0 { t!(", {} own lights unchanged", r.foreign) } else { String::new() };
            t!("created for {} lamp(s){other}", r.lamps)
        });
    }
    for (el, node, g, kind) in all.real.iter().map(|r| (r.el, &r.node, r.group, if r.high { t!("high") } else { t!("low") })).chain(all.shapes.iter().map(|s| (s.el, &s.node, s.group, t!("Light surface")))) {
        ui.horizontal(|ui| {
            if ui.small_button(icons::X).on_hover_text(t!("Remove entry from the XML (the node stays)")).clicked() {
                msg.report(t!("Real Lights"), o.map.edit_placeable(t!("Remove light"), |x, _| x.remove(el)), |_| t!("Entry removed").into());
            }
            ui.label(RichText::new(format!("{g} · {kind}")).color(theme.text_weak.c()));
            node_link_w(ui, o, node, requests, f32::INFINITY);
        });
    }
    let nodes = selection(&o.map);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(t!("Register selection as")).weak());
        for (label, hint, high) in [
            (t!("High"), t!("Light or group for high light quality"), Some(true)),
            (t!("Low"), t!("Light or group for low light quality"), Some(false)),
            (t!("Light surface"), t!("Mesh with emissive texture that glows with the group"), None),
        ] {
            if ui.add_enabled(!nodes.is_empty(), egui::Button::new(label).small()).on_hover_text(hint).on_disabled_hover_text(t!("Nothing selected")).clicked() {
                let r = o.map.edit_placeable(t!("Register light"), |x, map| {
                    let mut added = 0;
                    for &n in &nodes {
                        added += usize::from(match high {
                            Some(high) => x.add_real_light(map, n, high, group)?,
                            None => x.add_light_shape(map, n, group)?,
                        });
                    }
                    Ok(added)
                });
                msg.report(t!("Register light"), r, |n| t!("{n} entry/entries in group {group}"));
            }
        }
    });
}

fn generate(st: &LightsState, map: &mut MapDocument, group: usize, s: &RealLightSettings) -> Result<lights::RealLightReport, SceneError> {
    // Lampen vorab lesen: Während des Erzeugens gehört die Karte dem Schreiber
    let poses: HashMap<NodeId, Mat4> = map.placeable().map_or_else(HashMap::new, |x| lights::lights(x.doc()).lamps.iter().map(|l| (l.el, st.light(map, l))).collect());
    map.generate_real_lights(group, s, |l| poses.get(&l.el).copied().unwrap_or_default())
}
