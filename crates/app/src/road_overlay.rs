//! Road Toolkit im Viewport: Straßen und Kreuzungen anzeigen, Straßen zeichnen (mit Einrasten an vorhandenen),
//! Abschnitte (Gehweg, Leitplanke, …) entlang der Straße ziehen und die Live-Vorschau.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Pos2, Shape, Stroke};
use render::glam::{Vec2, Vec3};
use render::terrain::TerrainData;
use scene::roads::{JunctionInfo, Path, Road, RoadOverview, SectionKind, Side, SNAP};
use scene::spline::{cvs_from_edit_points, Curve};
use scene::{MapDocument, NodeId};
use shapes::SplineKind;

use crate::field_overlay::ray_terrain;
use crate::gizmo::View;
use crate::keybinds::{Command, Keybinds};
use crate::panels::OpenMap;
use crate::spline_overlay::{PointHandle, PointKind};

/// Fangradius von Griffen und Markern (Bildschirmpunkte).
const PICK_PX: f32 = 9.0;
/// Ein Straßenende rastet am Ende einer anderen Straße ein statt an ihrer Achse (m).
const END_SNAP: f32 = 8.0;
/// Kürzester Abschnitt (m).
const MIN_SECTION: f32 = 2.0;
/// Höhe der Linien über dem Gelände (m).
const LIFT: f32 = 0.15;

/// Straße beim Zeichnen.
#[derive(Default)]
pub struct RoadDraw {
    pub points: Vec<Vec3>,
    pub hover: Option<Vec3>,
    /// Der Zeiger rastet an einer vorhandenen Straße ein.
    pub snapped: bool,
    /// Vorhandene Straße verlängern (am Anfang?), sonst neue.
    pub extend: Option<(NodeId, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    From,
    To,
    Whole,
}

#[derive(Clone, Copy, Debug)]
struct SectionDrag {
    node: NodeId,
    index: usize,
    grip: Grip,
    /// Abstand Zeiger − Anfang beim Greifen des ganzen Abschnitts (m).
    grab: f32,
}

/// Schritte beim Ziehen eines Spline-Punkts.
pub enum PointStep<'a> {
    /// Ziel vor dem Verschieben anpassen (Einrasten).
    Target(&'a mut Vec3),
    Moved,
    /// Losgelassen, die Transaktion ist noch offen.
    Released,
}

#[derive(Default)]
pub struct RoadViewState {
    pub toolkit_open: bool,
    /// Meshes sofort nachziehen.
    pub live: bool,
    pub draw: Option<RoadDraw>,
    /// Einstellungen der nächsten gezeichneten Straße.
    pub template: Road,
    /// Gewählte Kreuzung (Mitte).
    pub junction: Option<Vec2>,
    /// Gewählter Abschnitt der gewählten Straße.
    pub section: Option<usize>,
    /// Meldung fürs Fenster (erfolgreich, Text).
    pub note: Option<(bool, String)>,
    hover: Option<(usize, Grip)>,
    drag: Option<SectionDrag>,
    pending: Vec<NodeId>,
    last: Option<(Instant, Duration)>,
    cache: Option<(u64, RoadOverview)>,
    /// Geländevorschau: Stand des Dokuments, neue Höhen, Zeitpunkt und Dauer der Berechnung.
    ground: Option<(u64, Arc<HashMap<usize, u16>>, Instant, Duration)>,
}

/// Farbe eines Abschnitts im Viewport und im Fenster.
pub fn section_color(kind: &SectionKind) -> Color32 {
    match kind {
        SectionKind::Sidewalk { .. } => Color32::from_rgb(120, 190, 255),
        SectionKind::Guardrail { .. } => Color32::from_rgb(255, 150, 60),
        SectionKind::Posts { .. } => Color32::from_rgb(240, 240, 240),
        SectionKind::Island { .. } => Color32::from_rgb(120, 220, 120),
    }
}

/// Buchstabe einer Zufahrt, wie im Fenster.
pub fn arm_letter(i: usize) -> char {
    (b'A' + (i % 26) as u8) as char
}

fn revision(map: &MapDocument) -> u64 {
    map.scene_revision() ^ map.raster_revision().rotate_left(32)
}

fn drape(t: Option<&TerrainData>, p: Vec2, fallback: f32) -> Vec3 {
    Vec3::new(p.x, t.and_then(|t| t.height_at_world(p.x, p.y)).unwrap_or(fallback) + LIFT, p.y)
}

/// Punkt neben der Achse, `lat` positiv = rechts.
fn beside(path: &Path, s: f32, lat: f32) -> Vec2 {
    let (p, d) = path.at(s);
    p + Vec2::new(-d.y, d.x) * lat
}

fn edge_at(path: &Path, edges: &[[f32; 2]], s: f32, side: usize) -> f32 {
    let i = path.s.partition_point(|&x| x < s).min(edges.len() - 1);
    edges[i][side]
}

/// Versätze, auf denen ein Abschnitt gezeichnet wird.
fn section_sides(side: Side, kind: &SectionKind) -> &'static [f32] {
    match (kind, side) {
        (SectionKind::Island { .. }, _) => &[0.0],
        (_, Side::Left) => &[-1.0],
        (_, Side::Right) => &[1.0],
        (_, Side::Both) => &[1.0, -1.0],
    }
}

impl RoadViewState {
    pub fn new() -> Self {
        Self { live: true, ..Default::default() }
    }

    /// Andere Map geöffnet.
    pub fn reset(&mut self) {
        *self = Self { toolkit_open: self.toolkit_open, live: self.live, template: std::mem::take(&mut self.template), ..Default::default() };
    }

    /// Texel, deren Höhe „Generieren“ ändern würde. Leer ohne Vorschau.
    pub fn preview_heights(&mut self, map: &MapDocument, ctx: &egui::Context) -> Arc<HashMap<usize, u16>> {
        if !self.toolkit_open || !self.live {
            self.ground = None;
            return Arc::default();
        }
        let revision = revision(map);
        match &self.ground {
            Some(g) if g.0 == revision => {}
            // Beim Ziehen nur so oft neu, dass es flüssig bleibt
            Some(g) if map.in_transaction() && g.2.elapsed() < (g.3 * 3).max(Duration::from_millis(100)) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            _ => {
                let start = Instant::now();
                let heights = if self.overview(map).pending.is_empty() { HashMap::new() } else { map.road_ground_preview().heights };
                self.ground = Some((revision, Arc::new(heights), Instant::now(), start.elapsed()));
            }
        }
        self.ground.as_ref().map(|g| g.1.clone()).unwrap_or_default()
    }

    /// Hinweis, solange das Gelände noch auf „Generieren“ wartet.
    pub fn pending_text(&mut self, map: &MapDocument) -> Option<String> {
        let n = self.overview(map).pending.len();
        let what = if self.live { t!("is only a preview") } else { t!("is not adjusted yet") };
        (n > 0).then(|| if n == 1 { t!("Terrain on 1 road {what}") } else { t!("Terrain on {n} roads {what}") })
    }

    /// Neue Straße zeichnen. Sie übernimmt die Einstellungen der gewählten Straße, die danach nicht mehr gewählt ist:
    /// So zeigt das Fenster, was als Nächstes entsteht.
    pub fn start_draw(&mut self, map: &mut MapDocument) {
        if let Some(i) = self.selected(map) {
            let road = self.overview(map).roads[i].road.road.clone();
            self.template = Road { id: 0, sections: Vec::new(), ..road };
        }
        map.selection.clear();
        self.section = None;
        self.draw = Some(RoadDraw::default());
    }

    pub fn overview(&mut self, map: &MapDocument) -> &RoadOverview {
        let revision = revision(map);
        if self.cache.as_ref().is_none_or(|c| c.0 != revision) {
            self.cache = Some((revision, map.road_overview()));
        }
        &self.cache.as_ref().expect("gerade gesetzt").1
    }

    /// Gewählte Straße: Index in [`Self::overview`].
    pub fn selected(&mut self, map: &MapDocument) -> Option<usize> {
        let node = map.selection.primary()?;
        let roads = &self.overview(map).roads;
        roads.iter().position(|r| r.road.node == node).or_else(|| {
            let of = map.road_of(node)?;
            roads.iter().position(|r| r.road.node == of)
        })
    }

    /// Live-Vorschau: Meshes und Verkehr zu `nodes` neu, höchstens so oft, dass das Ziehen flüssig bleibt.
    pub fn changed(&mut self, map: &mut MapDocument, nodes: &[NodeId]) {
        if !self.live {
            return;
        }
        for &n in nodes {
            if !self.pending.contains(&n) {
                self.pending.push(n);
            }
        }
        let wait = self.last.map_or(Duration::ZERO, |(_, cost)| (cost * 4).max(Duration::from_millis(120)));
        if !map.in_transaction() || self.last.is_none_or(|(at, _)| at.elapsed() >= wait) {
            self.flush(map);
        }
    }

    /// Ausstehende Vorschau erzeugen (vor dem Abschluss eines Ziehens).
    pub fn flush(&mut self, map: &mut MapDocument) {
        let nodes: Vec<NodeId> = std::mem::take(&mut self.pending).into_iter().filter(|&n| map.is_node(n)).collect();
        if nodes.is_empty() {
            return;
        }
        let start = Instant::now();
        if let Err(e) = map.generate_roads(Some(&nodes), false) {
            tracing::error!("{}", t!("Road preview: {e}"));
        }
        self.last = Some((Instant::now(), start.elapsed()));
    }

    /// Eine Änderung mitsamt Vorschau als ein Undo-Schritt. Beim Ziehen bleibt die Transaktion offen, bis die Maus
    /// losgelassen wird (die App schließt sie).
    pub fn edit(&mut self, map: &mut MapDocument, label: &str, dragging: bool, nodes: &[NodeId], f: impl FnOnce(&mut MapDocument) -> Result<(), scene::SceneError>) {
        map.begin_transaction(label);
        match f(map) {
            Ok(()) => self.changed(map, nodes),
            Err(e) => self.note = Some((false, format!("{label}: {e}"))),
        }
        if !dragging {
            self.flush(map);
            map.commit_transaction();
        }
    }

    /// Einrasten: Ende oder Achse einer anderen Straße, sonst `None`.
    fn snap(&mut self, map: &MapDocument, p: Vec3, skip: Option<NodeId>) -> Option<Vec3> {
        let q = Vec2::new(p.x, p.z);
        let mut best: Option<(f32, Vec3)> = None;
        for r in &self.overview(map).roads {
            let Some((path, _)) = r.axis.as_ref().filter(|_| Some(r.road.node) != skip) else { continue };
            let (s, d) = path.project(q);
            if d > r.road.road.width * 0.5 + SNAP || best.is_some_and(|b| d >= b.0) {
                continue;
            }
            let s = if path.closed { s } else if s < END_SNAP { 0.0 } else if s > path.len() - END_SNAP { path.len() } else { s };
            let a = path.at(s).0;
            best = Some((d, Vec3::new(a.x, path.height(s), a.y)));
        }
        best.map(|b| b.1)
    }

    /// Spline-Punkt einer Straße wird gezogen: Enden rasten ein, die Vorschau läuft mit.
    pub fn point_step(&mut self, map: &mut MapDocument, h: PointHandle, step: PointStep) {
        if !self.toolkit_open || map.road(h.node).is_none() {
            return;
        }
        match step {
            PointStep::Target(p) => {
                let last = map.spline(h.node).map_or(0, |s| if h.kind == PointKind::Control || s.kind == SplineKind::Linear { s.points.len() - 1 } else { s.points.len().saturating_sub(3) });
                if h.index == 0 || h.index == last {
                    if let Some(q) = self.snap(map, *p, Some(h.node)) {
                        *p = q;
                    }
                }
            }
            PointStep::Moved => self.changed(map, &[h.node]),
            PointStep::Released => self.flush(map),
        }
    }

    /// Eingaben: Zeichnen, Abschnitte ziehen, Kreuzung wählen. `true` = die Maus gehört dem Werkzeug.
    pub fn input(&mut self, ui: &egui::Ui, o: &mut OpenMap, view: &View, resp: &egui::Response, keys: Option<&Keybinds>, blocked: bool) -> bool {
        if self.draw.is_some() {
            return self.draw_input(ui, o, view, resp, keys);
        }
        if !self.toolkit_open {
            return false;
        }
        let (pointer, pressed, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.primary_down()));
        let mouse = pointer.map(|p| Vec2::new(p.x, p.y));
        if let Some(d) = self.drag {
            if keys.is_some_and(|k| ui.input(|i| k.pressed(i, Command::GizmoCancel))) {
                o.map.cancel_transaction();
                self.pending.clear();
                self.drag = None;
            } else if down {
                if let Some(q) = mouse.and_then(|m| o.terrain.as_deref().and_then(|t| ray_terrain(t, &view.ray(m)))) {
                    self.drag_to(&mut o.map, d, Vec2::new(q.x, q.z));
                }
            } else {
                self.flush(&mut o.map);
                o.map.commit_transaction();
                self.drag = None;
            }
            ui.ctx().request_repaint();
            return true;
        }
        self.hover = None;
        let Some(m) = mouse.filter(|_| resp.hovered() && !blocked) else { return false };
        if let Some((index, grip, grab, node)) = self.section_hit(o, view, m) {
            self.hover = Some((index, grip));
            ui.ctx().set_cursor_icon(if grip == Grip::Whole { CursorIcon::Grab } else { CursorIcon::ResizeHorizontal });
            if pressed {
                self.section = Some(index);
                self.drag = Some(SectionDrag { node, index, grip, grab });
                o.map.begin_transaction(t!("Drag section"));
            }
            return true;
        }
        if let Some(j) = self.junction_hit(o, view, m) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            if resp.clicked() {
                self.junction = Some(j);
                // Das Fenster zeigt nur Kreuzungen der gewählten Straße
                let selected = self.selected(&o.map);
                let overview = self.overview(&o.map);
                let arms = overview.junctions.iter().find(|x| x.pos == j).map(|x| x.arms.as_slice()).unwrap_or_default();
                if selected.is_some_and(|i| arms.iter().all(|a| a.road != i)) {
                    if let Some(a) = arms.iter().find(|a| a.through).or(arms.first()) {
                        o.map.selection.set([overview.roads[a.road].road.node]);
                    }
                }
            }
            return true;
        }
        false
    }

    fn drag_to(&mut self, map: &mut MapDocument, d: SectionDrag, q: Vec2) {
        let Some(mut road) = map.road(d.node) else { return };
        let Some((path, _)) = self.overview(map).roads.iter().find(|r| r.road.node == d.node).and_then(|r| r.axis.clone()) else { return };
        let Some(x) = road.sections.get_mut(d.index) else { return };
        let (s, (from, to)) = (path.project(q).0, (path.s_at(x.from), path.s_at(x.to)));
        let (from, to) = match d.grip {
            Grip::From => (s.min(to - MIN_SECTION).max(0.0), to),
            Grip::To => (from, s.max(from + MIN_SECTION).min(path.len())),
            Grip::Whole => {
                let a = (s - d.grab).clamp(0.0, (path.len() - (to - from)).max(0.0));
                (a, a + to - from)
            }
        };
        (x.from, x.to) = (path.t_at(from), path.t_at(to));
        match map.set_road(d.node, &road) {
            Ok(()) => self.changed(map, &[d.node]),
            Err(e) => tracing::error!("{}", t!("Drag section: {e}")),
        }
    }

    fn section_hit(&mut self, o: &OpenMap, view: &View, m: Vec2) -> Option<(usize, Grip, f32, NodeId)> {
        let i = self.selected(&o.map)?;
        let active = self.section;
        let t = o.terrain.as_deref();
        let r = &self.overview(&o.map).roads[i];
        let (path, edges) = r.axis.as_ref()?;
        let at = |s: f32, sign: f32, n: usize| {
            let lat = sign * (edge_at(path, edges, s, (sign > 0.0) as usize) + ribbon_offset(n));
            view.project(drape(t, beside(path, s, lat), path.height(s)))
        };
        let mut best: Option<(f32, (usize, Grip, f32, NodeId))> = None;
        for (n, x) in r.road.road.sections.iter().enumerate() {
            let (a, b) = (path.s_at(x.from), path.s_at(x.to));
            // Bei Überlappung gewinnt der im Fenster gewählte Abschnitt
            let bonus = if active == Some(n) { 3.0 } else { 0.0 };
            for &sign in section_sides(x.side, &x.kind) {
                for (s, grip) in [(a, Grip::From), (b, Grip::To)] {
                    if let Some(d) = at(s, sign, n).map(|q| q.distance(m) - bonus).filter(|d| *d <= PICK_PX - bonus) {
                        if best.is_none_or(|b| d - 6.0 < b.0) {
                            best = Some((d - 6.0, (n, grip, 0.0, r.road.node)));
                        }
                    }
                }
                let steps = ((b - a) / 3.0).ceil().clamp(1.0, 400.0) as usize;
                for k in 0..steps {
                    let (s0, s1) = (a + (b - a) * k as f32 / steps as f32, a + (b - a) * (k + 1) as f32 / steps as f32);
                    let (Some(p0), Some(p1)) = (at(s0, sign, n), at(s1, sign, n)) else { continue };
                    let e = p1 - p0;
                    let f = ((m - p0).dot(e) / e.length_squared().max(1e-6)).clamp(0.0, 1.0);
                    let d = (p0 + e * f).distance(m) - bonus;
                    if d <= 5.0 - bonus && best.is_none_or(|b| d < b.0) {
                        best = Some((d, (n, Grip::Whole, s0 + (s1 - s0) * f - a, r.road.node)));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    fn junction_hit(&mut self, o: &OpenMap, view: &View, m: Vec2) -> Option<Vec2> {
        let t = o.terrain.as_deref();
        let list = &self.overview(&o.map).junctions;
        let near = |j: &JunctionInfo| view.project(drape(t, j.pos, j.height)).map(|q| q.distance(m)).filter(|d| *d <= PICK_PX + 2.0);
        list.iter().filter(|j| !j.is_joint()).filter_map(|j| Some((near(j)?, j.pos))).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
    }

    fn draw_input(&mut self, ui: &egui::Ui, o: &mut OpenMap, view: &View, resp: &egui::Response, keys: Option<&Keybinds>) -> bool {
        let mut d = self.draw.take().expect("geprüft");
        let free = ui.input(|i| i.modifiers.shift);
        let hit = match (resp.hover_pos(), o.terrain.as_deref()) {
            (Some(p), Some(t)) => ray_terrain(t, &view.ray(Vec2::new(p.x, p.y))),
            _ => None,
        };
        let snapped = hit.filter(|_| !free).and_then(|p| self.snap(&o.map, p, d.extend.map(|e| e.0)));
        // Zurück am ersten Punkt: Rundkurs
        let closing = d.points.first().copied().filter(|a| d.extend.is_none() && !free && d.points.len() > 2 && hit.is_some_and(|p| Vec2::new(p.x - a.x, p.z - a.z).length() < END_SNAP));
        let snapped = closing.or(snapped);
        d.snapped = snapped.is_some();
        d.hover = snapped.or(hit);
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        let pressed = |command| keys.is_some_and(|keys| ui.input(|i| keys.pressed(i, command)));
        if pressed(Command::FieldCancel) {
            tracing::info!("{}", t!("Drawing road cancelled"));
            return true;
        }
        if pressed(Command::FieldRemovePoint) {
            d.points.pop();
        }
        let mut finish = pressed(Command::FieldFinish);
        if resp.double_clicked() {
            finish = true;
        } else if resp.clicked() {
            match d.hover {
                // Ein Doppelklick beginnt mit einem einfachen Klick auf dieselbe Stelle
                Some(p) if d.points.last().is_none_or(|l| l.distance(p) > 0.3) => {
                    d.points.push(p);
                    finish |= closing.is_some();
                }
                None if o.terrain.is_none() => tracing::warn!("{}", t!("Draw road: no terrain loaded")),
                _ => {}
            }
        }
        if finish {
            self.finish_draw(&mut o.map, d);
        } else {
            self.draw = Some(d);
        }
        true
    }

    fn finish_draw(&mut self, map: &mut MapDocument, d: RoadDraw) {
        let min = if d.extend.is_some() { 1 } else { 2 };
        if d.points.len() < min {
            self.note = Some((false, t!("Draw road: at least two points needed").into()));
            return;
        }
        map.begin_transaction(if d.extend.is_some() { t!("Extend road") } else { t!("Draw road") });
        let result = match d.extend {
            Some((node, at_start)) => d.points.iter().try_for_each(|&p| map.extend_road(node, p, at_start)).map(|()| node),
            None => map.create_road(&d.points, &self.template),
        };
        match result {
            Ok(node) => {
                self.changed(map, &[node]);
                self.flush(map);
                self.note = Some((true, t!("Road “{}” {} ({} points)", map.name(node), if d.extend.is_some() { t!("extended") } else { t!("drawn") }, d.points.len())));
            }
            Err(e) => self.note = Some((false, t!("Draw road: {e}"))),
        }
        map.commit_transaction();
    }

    pub fn paint(&mut self, painter: &egui::Painter, o: &OpenMap, view: &View, accent: Color32) {
        if !self.toolkit_open && self.draw.is_none() {
            return;
        }
        let t = o.terrain.as_deref();
        let selected = self.selected(&o.map);
        let (junction, section, hover) = (self.junction, self.section, self.hover.or(self.drag.map(|d| (d.index, d.grip))));
        self.overview(&o.map);
        let overview = &self.cache.as_ref().expect("gerade gebaut").1;
        let proj = |p: Vec3| view.project(p).map(|q| Pos2::new(q.x, q.y));
        // `None` unterbricht die Linie
        let line = |pts: &mut dyn Iterator<Item = Option<Vec3>>, stroke: Stroke| {
            let mut run = Vec::new();
            for p in pts.map(|p| p.and_then(proj)).chain([None]) {
                match p {
                    Some(q) => run.push(q),
                    None if run.len() > 1 => {
                        painter.add(Shape::line(std::mem::take(&mut run), stroke));
                    }
                    None => run.clear(),
                }
            }
        };
        for (i, r) in overview.roads.iter().enumerate() {
            let Some((path, edges)) = &r.axis else { continue };
            let on = selected == Some(i);
            let stroke = Stroke::new(if on { 2.0 } else { 1.0 }, if on { accent } else { Color32::from_white_alpha(110) });
            for (side, sign) in [(0, -1.0), (1, 1.0)] {
                line(&mut (0..path.p.len()).map(|k| (!r.inside[k][side]).then(|| drape(t, beside(path, path.s[k], sign * edges[k][side]), path.y[k]))), stroke);
            }
        }
        for j in &overview.junctions {
            let on = selected.is_some_and(|i| j.arms.iter().any(|a| a.road == i));
            let stroke = Stroke::new(if on { 2.0 } else { 1.0 }, if on { accent } else { Color32::from_white_alpha(110) });
            for rim in &j.rims {
                line(&mut rim.iter().map(|q| Some(drape(t, Vec2::new(q.x, q.z), q.y))), stroke);
            }
        }
        if let Some((path, edges, road)) = selected.and_then(|i| overview.roads[i].axis.as_ref().map(|a| (&a.0, &a.1, &overview.roads[i].road.road))) {
            for (n, x) in road.sections.iter().enumerate() {
                let (a, b) = (path.s_at(x.from), path.s_at(x.to));
                let color = section_color(&x.kind);
                let active = section == Some(n) || hover.is_some_and(|h| h.0 == n);
                let steps = ((b - a) / 3.0).ceil().clamp(1.0, 400.0) as usize;
                for &sign in section_sides(x.side, &x.kind) {
                    let at = |s: f32| {
                        let lat = sign * (edge_at(path, edges, s, (sign > 0.0) as usize) + ribbon_offset(n));
                        drape(t, beside(path, s, lat), path.height(s))
                    };
                    let points = |k: usize| Some(at(a + (b - a) * k as f32 / steps as f32));
                    line(&mut (0..=steps).map(points), Stroke::new(if active { 7.0 } else { 5.0 }, Color32::from_black_alpha(140)));
                    line(&mut (0..=steps).map(points), Stroke::new(if active { 4.5 } else { 3.0 }, color));
                    for (s, grip) in [(a, Grip::From), (b, Grip::To)] {
                        if let Some(q) = proj(at(s)) {
                            let r = if hover == Some((n, grip)) { 7.5 } else { 5.5 };
                            painter.circle(q, r, color, Stroke::new(1.5, Color32::BLACK));
                        }
                    }
                }
                if let Some(q) = proj(drape(t, beside(path, (a + b) * 0.5, section_sides(x.side, &x.kind)[0] * (edge_at(path, edges, (a + b) * 0.5, 0) + ribbon_offset(n) + 1.5)), 0.0)).filter(|_| active) {
                    label(painter, q, &format!("{} {:.0} m", x.kind.label(), b - a));
                }
            }
        }
        for j in overview.junctions.iter() {
            let Some(q) = proj(drape(t, j.pos, j.height)) else { continue };
            if j.is_joint() {
                painter.circle_filled(q, 3.0, Color32::from_white_alpha(160));
                continue;
            }
            let on = junction.is_some_and(|p| p.distance(j.pos) < 1.0);
            painter.circle(q, if on { 8.0 } else { 6.0 }, if on { accent } else { Color32::from_rgb(255, 210, 60) }, Stroke::new(1.5, Color32::BLACK));
            if on {
                for (k, a) in j.arms.iter().enumerate() {
                    if let Some(q) = proj(drape(t, j.pos + a.dir * 18.0, j.height)) {
                        label(painter, q, &arm_letter(k).to_string());
                    }
                }
            }
        }
        if let Some(d) = &self.draw {
            self.paint_draw(painter, d, o, view);
        }
    }

    fn paint_draw(&self, painter: &egui::Painter, d: &RoadDraw, o: &OpenMap, view: &View) {
        let t = o.terrain.as_deref();
        let proj = |p: Vec3| view.project(p).map(|q| Pos2::new(q.x, q.y));
        let yellow = Color32::from_rgb(255, 210, 60);
        let mut points = d.points.clone();
        let mut width = self.template.width;
        if let Some((node, at_start)) = d.extend {
            width = o.map.road(node).map_or(width, |r| r.width);
            // Anschluss an das vorhandene Ende zeigen
            if let Some(p) = self.cache.as_ref().and_then(|c| c.1.roads.iter().find(|r| r.road.node == node)?.axis.as_ref()) {
                let s = if at_start { 0.0 } else { p.0.len() };
                let q = p.0.at(s).0;
                points.insert(0, Vec3::new(q.x, p.0.height(s), q.y));
            }
        }
        points.extend(d.hover.filter(|h| points.last().is_none_or(|l| l.distance(*h) > 0.3)));
        if points.len() >= 2 {
            let curve = Curve::new(SplineKind::Cubic, false, &cvs_from_edit_points(false, &points)).polyline(12);
            let mut length = 0.0;
            for w in curve.windows(2) {
                let (a, b) = (Vec2::new(w[0].x, w[0].z), Vec2::new(w[1].x, w[1].z));
                length += a.distance(b);
                let n = Vec2::new(a.y - b.y, b.x - a.x).normalize_or_zero() * width * 0.5;
                for (k, stroke) in [(0.0, Stroke::new(2.0, yellow)), (1.0, Stroke::new(1.0, yellow.gamma_multiply(0.7))), (-1.0, Stroke::new(1.0, yellow.gamma_multiply(0.7)))] {
                    if let (Some(p), Some(q)) = (proj(drape(t, a + n * k, w[0].y)), proj(drape(t, b + n * k, w[1].y))) {
                        painter.line_segment([p, q], stroke);
                    }
                }
            }
            if let Some(q) = points.last().and_then(|p| proj(*p)) {
                label(painter, q + egui::vec2(0.0, -20.0), &format!("{length:.0} m"));
            }
        }
        for q in d.points.iter().filter_map(|p| proj(*p)) {
            painter.circle(q, 4.5, yellow, Stroke::new(1.0, Color32::BLACK));
        }
        if let Some(q) = d.hover.filter(|_| d.snapped).and_then(proj) {
            painter.circle_stroke(q, 10.0, Stroke::new(2.5, Color32::from_rgb(120, 220, 120)));
        }
    }
}

/// Mehrere Abschnitte liegen nebeneinander statt übereinander (m neben dem Fahrbahnrand).
fn ribbon_offset(n: usize) -> f32 {
    1.0 + (n % 5) as f32 * 0.9
}

fn label(painter: &egui::Painter, at: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(13.0), Color32::WHITE);
    let rect = Align2::CENTER_CENTER.anchor_size(at, galley.size() + egui::vec2(8.0, 4.0));
    painter.rect_filled(rect, 3.0, Color32::from_black_alpha(180));
    painter.galley(rect.min + egui::vec2(4.0, 2.0), galley, Color32::WHITE);
}
