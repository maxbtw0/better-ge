use super::*;
use scene::animation::anim::Key;
use scene::Command;

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="tor" version="1.6">
  <Files/>
  <Scene>
    <TransformGroup name="tor" nodeId="4"/>
    <TransformGroup name="rad" nodeId="7"/>
  </Scene>
</i3D>
"#;

struct Harness {
    ctx: egui::Context,
    theme: Theme,
    st: AnimationState,
    o: OpenMap,
    time: f64,
    out: Option<egui::FullOutput>,
}

fn harness() -> Harness {
    let doc = i3dxml::Document::parse(I3D).unwrap();
    let map = MapDocument::from_document(doc, None, scene::PathConfig::with_game_dir("G:/game"));
    let table = crate::render_sync::MeshTable::default();
    let sync = crate::render_sync::RenderSync::extract(&map, &table);
    let refs = crate::references::RefLibrary::new(map.path_config().clone(), 1, Arc::new(|| {}));
    let terrain_tex = crate::terrain_tex::TerrainTexState::start(&map, || {});
    let foliage = crate::foliage::FoliageState::start(&map, || {});
    let o = OpenMap { map, table, sync, refs, terrain_tex, foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() };
    let ctx = egui::Context::default();
    let theme = Theme::default();
    theme.apply(&ctx);
    let mut h = Harness { ctx, theme, st: AnimationState::default(), o, time: 0.0, out: None };
    h.frame(Vec::new());
    h
}

impl Harness {
    fn frame(&mut self, events: Vec<egui::Event>) {
        self.step(events, true, false);
    }

    /// Ein Bild der App: Fenster (falls sichtbar), danach [`tick`].
    fn step(&mut self, events: Vec<egui::Event>, visible: bool, dragging: bool) {
        self.time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(460.0, 1000.0))),
            events,
            time: Some(self.time),
            predicted_dt: 0.1,
            ..Default::default()
        };
        let (st, o, theme) = (&mut self.st, &mut self.o, &self.theme);
        let mut requests = Vec::new();
        self.out = Some(self.ctx.run_ui(raw, |root| {
            if visible {
                ui(root, st, Some(&mut *o), theme, &mut requests);
            }
        }));
        tick(&mut self.st, Some(&mut self.o), dragging, 0.1, &self.ctx);
    }

    fn click(&mut self, text: &str) {
        let shapes = &self.out.as_ref().unwrap().shapes;
        let pos = shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()),
            _ => None,
        });
        let pos = pos.unwrap_or_else(|| panic!("„{text}“ nicht gefunden"));
        self.frame(vec![egui::Event::PointerMoved(pos), press(pos, true)]);
        self.frame(vec![press(pos, false)]);
        self.frame(Vec::new());
    }

    fn node(&self, name: &str) -> NodeId {
        self.o.map.find_by_name(name).unwrap()
    }

    fn world_x(&self, name: &str) -> f32 {
        self.o.map.world_matrix(self.node(name)).unwrap().w_axis.x
    }

    fn keys(&self, node_id: u32) -> Vec<Key> {
        let clip = self.st.clip.get(self.o.map.animation().unwrap()).unwrap();
        clip.track(node_id).map(|t| t.keys.clone()).unwrap_or_default()
    }

    /// Zieht einen Node im Viewport nach `x`.
    fn drag(&mut self, name: &str, x: f32) {
        let n = self.node(name);
        self.o.map.selection.set([n]);
        self.o.map.begin_transaction("Transformieren");
        for part in [0.5, 1.0] {
            let transform = Transform { translation: Vec3::new(x * part, 0.0, 0.0), ..Transform::IDENTITY };
            self.o.map.execute(Command::SetTransform { node: n, transform }).unwrap();
            self.step(Vec::new(), true, true);
        }
        self.o.map.commit_transaction();
        self.frame(Vec::new());
    }

    /// Clip „auf“, in dem „tor“ in 1 s von 0 nach 10 fährt.
    fn with_clip(mut self) -> Harness {
        let at = self.o.map.add_clip("set", "auf", 1000.0).unwrap();
        for (t, x) in [(0.0, 0.0), (1000.0, 10.0)] {
            let pose = Pose { translation: Some([x, 0.0, 0.0]), ..Default::default() };
            self.o.map.set_animation_key(at, self.node("tor"), t, pose).unwrap();
        }
        self.frame(Vec::new());
        self
    }
}

fn press(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

#[test]
fn moving_an_object_records_a_key_and_leaves_the_i3d_alone() {
    let mut h = harness();
    h.click(&format!("{} Neuer Clip", icons::PLUS));
    let before = h.o.map.document().write();
    h.st.seek(1000.0);
    h.frame(Vec::new());
    h.drag("tor", 10.0);
    let keys = h.keys(4);
    assert_eq!(keys.iter().map(|k| (k.time, k.pose.translation.unwrap()[0])).collect::<Vec<_>>(), [(0.0, 0.0), (1000.0, 10.0)], "Ruhelage am Anfang");
    assert!(keys[0].pose.scale.is_none());
    assert_eq!(h.o.map.document().write(), before);
    assert_eq!(h.world_x("tor"), 10.0, "Vorschau zeigt den neuen Key");
    // Die nächste Bewegung beginnt bei der gezeigten Lage
    assert_eq!(crate::gizmo::drag_targets(&h.o.map)[0].start.translation.x, 10.0);
    assert_eq!(crate::gizmo::targets(&h.o.map)[0].start.translation.x, 0.0);
    assert_eq!(h.o.map.undo_label(), Some("Keyframe aufnehmen"));
    h.o.map.undo();
    h.frame(Vec::new());
    assert!(h.keys(4).is_empty(), "ein Undo-Schritt");
    assert_eq!(h.world_x("tor"), 0.0);
}

#[test]
fn without_recording_moving_ends_the_preview() {
    let mut h = harness().with_clip();
    h.st.auto_key = false;
    h.st.seek(500.0);
    h.frame(Vec::new());
    assert_eq!(h.world_x("tor"), 5.0);
    assert!(!h.o.map.preview_keying);
    h.drag("tor", 3.0);
    assert!(!h.st.active && !h.o.map.has_preview());
    assert_eq!(h.o.map.local_transform(h.node("tor")).translation.x, 3.0, "gewöhnliche Bewegung");
    assert_eq!(h.keys(4).len(), 2);
}

#[test]
fn cancelled_moves_record_nothing() {
    let mut h = harness().with_clip();
    h.st.seek(500.0);
    h.frame(Vec::new());
    let n = h.node("tor");
    let undo = h.o.map.undo_id();
    h.o.map.selection.set([n]);
    h.o.map.begin_transaction("Transformieren");
    h.o.map.execute(Command::SetTransform { node: n, transform: Transform { translation: Vec3::X, ..Transform::IDENTITY } }).unwrap();
    h.step(Vec::new(), true, true);
    h.o.map.cancel_transaction();
    h.frame(Vec::new());
    assert_eq!((h.o.map.undo_id(), h.keys(4).len(), h.world_x("tor")), (undo, 2, 5.0));
}

#[test]
fn playing_loops_or_stops_and_ends_with_the_window() {
    let mut h = harness().with_clip();
    let before = h.o.map.document().write();
    h.click(&format!("{} Abspielen", icons::PLAY));
    assert!(h.st.playing && h.world_x("tor") > 0.0);
    for _ in 0..12 {
        h.frame(Vec::new());
    }
    assert!(h.st.playing && h.st.time < 1000.0, "Schleife");
    h.st.looping = false;
    for _ in 0..12 {
        h.frame(Vec::new());
    }
    assert!(!h.st.playing);
    assert_eq!((h.st.time, h.world_x("tor")), (1000.0, 10.0));
    assert_eq!(h.o.map.document().write(), before);
    // Fenster zu oder hinter einem anderen Tab
    h.step(Vec::new(), false, false);
    assert!(!h.st.active && !h.o.map.has_preview());
    assert_eq!(h.world_x("tor"), 0.0);
}

#[test]
fn another_preview_takes_over() {
    let mut h = harness().with_clip();
    h.st.seek(500.0);
    h.frame(Vec::new());
    let pose = [(h.node("rad"), Transform { translation: Vec3::splat(2.0), ..Transform::IDENTITY }, true)];
    assert!(h.o.map.drive_preview(PreviewOwner::Placeable, true, &pose));
    h.frame(Vec::new());
    assert!(!h.st.active, "gibt nach, statt um die Anzeige zu streiten");
    assert_eq!((h.world_x("tor"), h.world_x("rad")), (0.0, 2.0));
}

/// Einen Key in der Zeitleiste ziehen: ein Undo-Schritt, Keys außerhalb bleiben.
#[test]
fn dragging_a_key_moves_it() {
    let mut h = harness().with_clip();
    let at = h.st.clip;
    let tor = h.node("tor");
    let pose = |x| Pose { translation: Some([x, 0.0, 0.0]), ..Default::default() };
    h.o.map.set_animation_key(at, tor, 500.0, pose(5.0)).unwrap();
    h.o.map.set_animation_key(at, tor, 1800.0, pose(18.0)).unwrap();
    h.frame(Vec::new());
    h.frame(Vec::new());
    // Rauten sind die einzigen gefüllten Vielecke mit vier Punkten
    let diamonds: Vec<Pos2> = h.out.as_ref().unwrap().shapes.iter().filter_map(|c| match &c.shape {
        egui::Shape::Path(p) if p.closed && p.points.len() == 4 => Some(p.visual_bounding_rect().center()),
        _ => None,
    }).collect();
    assert_eq!(diamonds.len(), 3, "der Key hinter dem Ende wird nicht als Raute gezeigt");
    let (from, end) = (diamonds[1], diamonds[2]);
    let to = Pos2::new(from.x + (end.x - from.x) * 0.5, from.y);
    h.frame(vec![egui::Event::PointerMoved(from)]);
    h.frame(vec![press(from, true)]);
    h.frame(vec![egui::Event::PointerMoved(from.lerp(to, 0.5))]);
    h.frame(vec![egui::Event::PointerMoved(to)]);
    h.frame(vec![press(to, false)]);
    h.frame(Vec::new());
    let times: Vec<f32> = h.keys(4).iter().map(|k| k.time).collect();
    assert!((times[1] - 750.0).abs() < 3.0, "{times:?}");
    assert_eq!([times[0], times[2], times[3]], [0.0, 1000.0, 1800.0]);
    assert_eq!(h.st.key, Some(KeyRef { node_id: 4, index: 1 }));
    assert!(h.o.map.selection.contains(tor));
    assert_eq!(h.o.map.undo_label(), Some("Keyframe verschieben"));
    h.o.map.undo();
    assert_eq!(h.keys(4)[1].time, 500.0);

    // Der gewählte Key lässt sich löschen
    h.frame(Vec::new());
    h.click(&format!("{} Keyframe löschen", icons::TRASH));
    assert_eq!(h.keys(4).len(), 3);
}

#[test]
fn ruler_steps_are_readable() {
    assert_eq!([nice_step(0.7), nice_step(30.0), nice_step(200.0), nice_step(1500.0)], [1.0, 50.0, 200.0, 2000.0]);
}
