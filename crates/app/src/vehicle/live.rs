//! Config-Preview: zeigt die gewählte Konfiguration direkt am offenen Modell.
//!
//! Alles liegt nur in der Anzeige, die i3d bleibt unverändert: Sichtbarkeit und Klappstellung als Vorschau-Pose
//! ([`scene::PreviewOwner::Vehicle`]), Räder und Anbauteile als [`RefLibrary::attach`], Lack als Farbe der Materialtabelle.
//! Ausgeschaltet gilt wieder genau der Stand der i3d.
use super::{Config, Plan};
use crate::panels::{icons::IconsState, OpenMap};
use crate::presets;
use crate::references::{Attachment, RefLibrary, RefPart};
use crate::textures::TextureManager;
use eframe::egui;
use scene::{MapDocument, NodeId, PreviewOwner};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct Live {
    /// Haken im Fenster.
    pub on: bool,
    shown: Option<Shown>,
}

struct Shown {
    config: Arc<Config>,
    revision: u64,
    visibility: HashMap<NodeId, bool>,
    /// Stand der Szene. Eine Bearbeitung liest ihren Node neu aus der i3d und beendet damit seine Pose.
    scene: u64,
}

/// Farben und Bauteile eines Plans in Anzeigeform.
struct Look {
    visibility: HashMap<NodeId, bool>,
    tints: HashMap<u32, String>,
    attached: HashMap<NodeId, Vec<Attachment>>,
    part_tints: HashMap<usize, String>,
}

impl Look {
    fn new(map: &MapDocument, refs: &mut RefLibrary, plan: Plan) -> Look {
        let library = presets::Library::load(&map.path_config().data_dir);
        let mut tints = HashMap::new();
        for (slot, name) in &plan.paints {
            let Some(color) = presets::paint_color(&library, name) else { continue };
            for m in map.materials().iter().filter(|m| m.name == *slot && presets::has_vehicle_shader(map, m)) {
                tints.insert(m.material_id, color.clone());
            }
        }
        let mut attached: HashMap<NodeId, Vec<Attachment>> = HashMap::new();
        let mut part_tints = HashMap::new();
        for p in plan.parts {
            let file = refs.request_part(&p.file, Some(RefPart { node: p.node, origin: p.origin }));
            attached.entry(p.link).or_default().push((file, p.local));
            if let Some(color) = p.paint.and_then(|name| presets::paint_color(&library, &name)) {
                part_tints.insert(file, color);
            }
        }
        let mut visibility = plan.visibility;
        visibility.extend(plan.effects.into_iter().map(|n| (n, false)));
        Look { visibility, tints, attached, part_tints }
    }

    fn apply(self, o: &mut OpenMap, textures: Option<&mut TextureManager>) -> HashMap<NodeId, bool> {
        let changed = o.refs.attach(self.attached, self.part_tints);
        if let Some(tm) = textures {
            if tm.tints != self.tints {
                tm.tints = self.tints;
                tm.request_map(&o.map);
            }
            tm.retint_refs(&o.refs, &changed, &|s| o.map.resolve_path(s));
        }
        self.visibility
    }
}

fn same_groups(a: &Config, b: &Config) -> bool {
    Arc::ptr_eq(&a.xml, &b.xml) && a.groups.iter().map(|g| g.selected).eq(b.groups.iter().map(|g| g.selected))
}

/// Je Bild vor dem Abgleich mit dem Renderer. `dragging`: Der Nutzer bewegt gerade etwas. `true`: Materialtabelle
/// abgleichen.
pub fn tick(st: &mut IconsState, open: Option<&mut OpenMap>, textures: Option<&mut TextureManager>, window_open: bool, dragging: bool, ctx: &egui::Context) -> bool {
    let Some(o) = open else {
        st.live = Live::default();
        return false;
    };
    let live = &mut st.live;
    // Fenster geschlossen oder Vorschau eines anderen Fensters gestartet
    let replaced = live.shown.is_some() && o.map.preview_owner() != Some(PreviewOwner::Vehicle);
    if !window_open || replaced {
        live.on = false;
    }
    let config = st.shop.as_ref().filter(|_| live.on).and_then(|f| Some((&f.xml, st.configs.get(&f.xml)?)));
    let Some((xml, config)) = config else {
        if live.shown.take().is_none() {
            return false;
        }
        o.map.drive_preview(PreviewOwner::Vehicle, false, &[]);
        Look { visibility: HashMap::new(), tints: HashMap::new(), attached: HashMap::new(), part_tints: HashMap::new() }.apply(o, textures);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        return true;
    };
    if dragging {
        return false;
    }
    let old = live.shown.take();
    let revision = o.map.node_revision();
    let same = old.as_ref().is_some_and(|s| s.revision == revision && same_groups(&s.config, config));
    if old.as_ref().is_some_and(|s| same && s.config.pose == config.pose && o.map.scene_revision() == s.scene) {
        live.shown = old;
        return false;
    }
    let visibility = match old {
        Some(s) if same => s.visibility,
        _ => match Plan::new(&o.map, xml, config) {
            Ok(plan) => Look::new(&o.map, &mut o.refs, plan).apply(o, textures),
            Err(e) => {
                st.status.fail(format!("{} – {e}", xml.display()));
                live.on = false;
                // Reste der vorigen Variante räumt das nächste Bild ab.
                live.shown = old;
                ctx.request_repaint();
                return false;
            }
        },
    };
    config.pose_scene(&mut o.map, &visibility);
    o.map.own_preview(PreviewOwner::Vehicle);
    live.shown = Some(Shown { config: config.clone(), revision, visibility, scene: o.map.scene_revision() });
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    !same
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::tests::{fake_upload, temp_dir, tri_mesh, write_i3d};
    use crate::render_sync::{MeshTable, RenderSync};
    use render::glam::Vec3;
    use scene::icon::{IconFile, IconKind};
    use scene::{Command, PathConfig, Transform};

    const XML: &str = r#"<vehicle>
  <wheelConfigurations>
    <wheelConfiguration name="Schmal"><objectChange node="fender" visibilityActive="false" visibilityInactive="true"/></wheelConfiguration>
    <wheelConfiguration name="Breit"><wheels><wheel filename="wheel.xml"><physics driveNode="drive"/></wheel></wheels></wheelConfiguration>
  </wheelConfigurations>
  <effectNode effectNode="0>2"/>
  <i3dMappings><i3dMapping id="fender" node="0>0"/><i3dMapping id="drive" node="0>1"/></i3dMappings>
</vehicle>"#;

    struct Harness {
        st: IconsState,
        o: OpenMap,
        xml: std::path::PathBuf,
    }

    impl Harness {
        fn new(tag: &str) -> Harness {
            let dir = temp_dir(tag);
            let shape = r#"<Shape name="rim" shapeId="3" materialIds="1" nodeId="1" translation="0 0 0"/>"#;
            write_i3d(&dir, "rim", "", r#"<Material name="m" materialId="1"/>"#, shape, vec![tri_mesh(3, "rim")]);
            std::fs::write(dir.join("wheel.xml"), r#"<wheel><default><outerRim filename="rim.i3d" node="0"/></default></wheel>"#).unwrap();
            let xml = dir.join("vehicle.xml");
            std::fs::write(&xml, XML).unwrap();
            let scene = r#"<TransformGroup name="body" nodeId="1">
                <TransformGroup name="fender" nodeId="2"/><TransformGroup name="drive" translation="2 0 0" nodeId="3"/><TransformGroup name="dust" nodeId="4"/>
              </TransformGroup>"#;
            let source = write_i3d(&dir, "vehicle", "", "", scene, vec![]);
            let map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&dir), load_shapes: true }).unwrap();
            let refs = RefLibrary::new(map.path_config().clone(), 0, Arc::new(|| {}));
            let table = MeshTable::default();
            let sync = RenderSync::extract_with(&map, &table, Some(&refs));
            let foliage = crate::foliage::FoliageState::start(&map, || {});
            let o = OpenMap { map, table, sync, refs, terrain_tex: Default::default(), foliage, terrain: None, fields_config: Default::default(), placeable_searched: false, last_view_ray: None, skin: Default::default() };
            let mut st = IconsState::default();
            st.configs.insert(xml.clone(), Arc::new(Config::load(&xml).unwrap()));
            st.shop = Some(IconFile { source, xml: xml.clone(), path: Default::default(), kind: IconKind::Store });
            Harness { st, o, xml }
        }

        fn tick(&mut self, window: bool) {
            tick(&mut self.st, Some(&mut self.o), None, window, false, &egui::Context::default());
            self.o.refs.load_blocking(&mut fake_upload(&mut 0));
            self.o.map.take_changes();
            self.o.sync = RenderSync::extract_with(&self.o.map, &self.o.table, Some(&self.o.refs));
        }

        fn select(&mut self, i: usize) {
            Arc::make_mut(self.st.configs.get_mut(&self.xml).unwrap()).select(0, i);
        }

        fn node(&self, name: &str) -> NodeId {
            self.o.map.find_by_name(name).unwrap()
        }

        fn visible(&self, name: &str) -> bool {
            self.o.map.is_visible(self.node(name))
        }

        fn wheels(&self) -> Vec<Vec3> {
            self.o.sync.instances.iter().filter(|i| i.visible).map(|i| i.model.w_axis.truncate()).collect()
        }
    }

    #[test]
    fn configuration_is_shown_on_the_open_model_and_removed_again() {
        let mut h = Harness::new("live-config");
        let before = h.o.map.document().write();
        h.tick(true);
        assert!(h.visible("fender") && h.visible("dust") && h.wheels().is_empty(), "ohne Haken unverändert");
        h.st.live.on = true;
        h.tick(true);
        assert!(!h.visible("fender") && !h.visible("dust") && h.wheels().is_empty());
        h.select(1);
        h.tick(true);
        assert!(h.visible("fender"));
        assert_eq!(h.wheels(), [Vec3::new(2.0, 0.0, 0.0)], "Rad sitzt am driveNode");
        // Das Rad folgt einer Bearbeitung des echten Modells
        let node = h.node("drive");
        h.o.map.execute(Command::SetTransform { node, transform: Transform { translation: Vec3::new(5.0, 0.0, 0.0), ..Transform::IDENTITY } }).unwrap();
        h.tick(true);
        assert_eq!(h.wheels(), [Vec3::new(5.0, 0.0, 0.0)]);
        h.o.map.undo();
        assert_eq!(h.o.map.document().write(), before, "i3d unverändert");
        h.st.live.on = false;
        h.tick(true);
        assert!(h.visible("fender") && h.visible("dust") && h.wheels().is_empty() && !h.o.map.has_preview());
    }

    #[test]
    fn hidden_nodes_stay_as_the_user_left_them_afterwards() {
        let mut h = Harness::new("live-hidden");
        let node = h.node("fender");
        h.o.map.execute(Command::SetVisibility { node, visible: false }).unwrap();
        h.select(1);
        h.st.live.on = true;
        h.tick(true);
        assert!(h.visible("fender"), "Variante blendet ein");
        // Eine Bearbeitung des Nodes beendet seine Pose, die Vorschau setzt sie neu
        h.o.map.execute(Command::SetTransform { node, transform: Transform { translation: Vec3::Y, ..Transform::IDENTITY } }).unwrap();
        h.tick(true);
        assert!(h.visible("fender"));
        h.st.live.on = false;
        h.tick(true);
        assert!(!h.visible("fender"), "vorher ausgeblendet");
    }

    #[test]
    fn closing_the_window_or_another_preview_ends_it() {
        let mut h = Harness::new("live-end");
        h.select(1);
        h.st.live.on = true;
        h.tick(true);
        assert_eq!(h.wheels().len(), 1);
        h.tick(false);
        assert!(!h.st.live.on && h.wheels().is_empty() && h.visible("dust"));
        h.st.live.on = true;
        h.tick(true);
        let pose = [(h.node("body"), Transform::IDENTITY, true)];
        assert!(h.o.map.drive_preview(PreviewOwner::Animation, true, &pose));
        h.tick(true);
        assert!(!h.st.live.on && h.wheels().is_empty() && h.visible("dust"));
        assert_eq!(h.o.map.preview_owner(), Some(PreviewOwner::Animation));
    }
}
