//! GPU-Ressourcen der konfigurierten Vorschau.
use super::*;
use crate::{references::RefLibrary, render_sync, textures::TextureManager, vehicle};
use render::{
    wgpu::{Device, Queue},
    SceneRenderer,
};
use scene::{icon::IconFile, MapDocument};
use std::sync::Arc;

pub struct Prepared {
    scene: SceneRenderer,
    target: IconTarget,
    instances: Vec<SceneInstance>,
    map: MapDocument,
    skin: crate::skinning::Skinning,
    queue: Queue,
    table: render_sync::MeshTable,
    refs: RefLibrary,
    hidden: std::collections::HashSet<NodeId>,
}
impl Prepared {
    pub fn load(file: &IconFile, config: &vehicle::Config, paths: PathConfig, device: &Device, queue: &Queue) -> Result<Self, String> {
        let mut map = MapDocument::open_with(&file.source, scene::OpenOptions { paths: paths.clone(), ..Default::default() }).map_err(|e| e.to_string())?;
        let hidden = vehicle::assemble(&mut map, &file.xml, config)?;
        let mut scene = SceneRenderer::new(device, queue, Default::default());
        let (geometry, table) = render_sync::build_geometry(&map);
        scene.set_geometry(device, queue, &geometry);
        let mut refs = RefLibrary::new(paths.clone(), 0, Arc::new(|| {}));
        refs.request_map(&map);
        refs.load_blocking(&mut |b| scene.append_geometry(device, queue, b));
        let mut textures = TextureManager::new(scene.texture_caps(), 4096, Arc::new(|| {}));
        textures.request_map(&map);
        textures.request_refs(&refs, &|s| map.resolve_path(s));
        while !textures.is_idle() {
            textures.pump(device, queue, &mut scene, false);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        textures.sync_materials(&map, &refs, &mut scene, device, queue);
        scene.wait_for_shaders(device, queue);
        if let Ok(bytes) = std::fs::read(paths.data_dir.join("shared/default_env.dds")) {
            if let Ok(cube) = render::assets::dds::cube_map(&bytes) {
                let _ = scene.set_environment(device, queue, Some(&cube));
            }
        }
        let target = IconTarget::new(device, &scene);
        let skin = crate::skinning::Skinning::new(&map, &table);
        map.take_changes();
        let mut prepared = Self { scene, target, skin, queue: queue.clone(), instances: Vec::new(), map, table, refs, hidden };
        prepared.pose(config);
        Ok(prepared)
    }

    pub fn pose(&mut self, config: &vehicle::Config) {
        config.pose_scene(&mut self.map, &Default::default());
        let changes = self.map.take_changes();
        for n in self.skin.affected(&self.map, &self.table, &changes, false) {
            if let Some(d) = self.skin.deform(&self.map, &self.table, n) {
                crate::app::upload_skin(&mut self.scene, &self.queue, &self.table, &d);
            }
        }
        let mut sync = render_sync::RenderSync::extract_with(&self.map, &self.table, Some(&self.refs));
        for &node in &self.hidden {
            if let Some(&(start, count)) = sync.node_slots.get(&node) {
                for instance in &mut sync.instances[start as usize..(start + count) as usize] {
                    instance.visible = false;
                }
            }
        }
        self.instances = sync.instances;
    }

    pub fn render(&mut self, device: &Device, queue: &Queue, options: &IconOptions, size: u32) -> Option<IconImage> {
        self.scene.render_icon(device, queue, &mut self.target, &self.instances, &view(options, (0.0, 0.0)), size)
    }
}

#[test]
#[ignore = "benötigt FS25 und wgpu-Adapter"]
fn tractor_shop_gpu() {
    use render::wgpu;
    let paths = PathConfig::default();
    let xml = paths.data_dir.join("vehicles/fendt/vario700/vario700.xml");
    let file = IconFile { source: xml.with_extension("i3d"), xml, path: PathBuf::new(), kind: IconKind::Store };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let mut desc = wgpu::DeviceDescriptor::default();
    render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    let mut config = vehicle::Config::load(&file.xml).unwrap();
    let mut shop = Prepared::load(&file, &config, paths.clone(), &device, &queue).unwrap();
    let image = shop.render(&device, &queue, &IconOptions::default(), 1024).unwrap().resize(512);
    assert!(image.bounds().is_some());
    let pixels = image.to_rgba8();
    let green = pixels.chunks_exact(4).filter(|p| p[3] > 200 && p[1] > 50 && p[1] > p[0].saturating_add(12) && p[1] > p[2].saturating_add(12)).count();
    if let Some(path) = std::env::var_os("BETTERGE_ICON_PROOF") {
        let path = PathBuf::from(path);
        scene::icon::write_files(&[(path, encode::png(512, 512, &pixels).unwrap())], &PathConfig::default(), true).unwrap();
    }
    assert!(green > 500, "Lack fehlt, nur {green} grüne Pixel");
    drop(shop);
    let red = |bytes: &[u8]| bytes.chunks_exact(4).filter(|p| p[0] > 80 && p[1] < 40 && p[2] < 40 && p[3] > 200).count();
    let group = |name: &str| config.groups.iter().position(|g| g.tag == name).unwrap();
    let (rims, motor, consumer, wheels) =
        (group("rimColorConfiguration"), group("motorConfiguration"), group("consumerConfiguration"), group("wheelConfiguration"));
    config.select(motor, 2);
    assert_eq!(config.groups[consumer].selected, 2);
    config.select(rims, 1);
    config.select(wheels, 2);
    let mut variant = Prepared::load(&file, &config, paths, &device, &queue).unwrap();
    let second = variant.render(&device, &queue, &IconOptions::default(), 1024).unwrap().resize(512).to_rgba8();
    if let Some(path) = std::env::var_os("BETTERGE_ICON_PROOF") {
        let path = PathBuf::from(path).with_file_name("icon-variant.png");
        scene::icon::write_files(&[(path, encode::png(512, 512, &second).unwrap())], &PathConfig::default(), true).unwrap();
    }
    assert!(red(&pixels) > red(&second) + 500, "Felgenfarbe nicht übernommen");
}

#[test]
#[ignore = "benötigt FS25 und wgpu-Adapter"]
fn jaguar_effects_gpu() {
    use render::wgpu;
    let paths = PathConfig::default();
    let xml = paths.data_dir.join("vehicles/claas/jaguar990TT/jaguar990TT.xml");
    let file = IconFile { source: xml.with_extension("i3d"), xml, path: PathBuf::new(), kind: IconKind::Store };
    let mut config = vehicle::Config::load(&file.xml).unwrap();
    let mut map = MapDocument::open(&file.source).unwrap();
    let effects: Vec<_> = map.nodes().iter().copied().filter(|&n| effect_shape(&map, n)).collect();
    assert_eq!(effects.len(), 9);
    let hidden = vehicle::assemble(&mut map, &file.xml, &config).unwrap();
    assert!(effects.iter().all(|n| hidden.contains(n)));
    for (side, front) in [("Left", "bigWheelFront"), ("Right", "bigWheelFront3")] {
        let track = map.nodes().iter().copied().find(|&n| map.name(n) == format!("terraTrack{side}")).unwrap();
        for (wheel, anchor) in [("bigWheelsBack2", "Back"), (front, "Front")] {
            let actual = map.subtree(track).iter().copied().find(|&n| map.name(n) == wheel).unwrap();
            let expected = map.nodes().iter().copied().find(|&n| map.name(n) == format!("wheel{anchor}{side}")).unwrap();
            let error = (map.world_matrix(actual).unwrap().w_axis - map.world_matrix(expected).unwrap().w_axis).length();
            assert!(error < 0.002, "{side} {wheel} um {error} m versetzt");
        }
    }
    drop(map);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let mut desc = wgpu::DeviceDescriptor::default();
    render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    let mut shop = Prepared::load(&file, &config, paths, &device, &queue).unwrap();
    if let Some(path) = std::env::var_os("BETTERGE_ICON_PROOF") {
        let path = PathBuf::from(path).with_file_name("icon-jaguar-folded.png");
        let pixels = shop.render(&device, &queue, &IconOptions::preset(IconKind::Mod), 1024).unwrap().resize(512).over(&base_mod_icon(512).unwrap()).to_rgba8();
        scene::icon::write_files(&[(path, encode::png(512, 512, &pixels).unwrap())], &PathConfig::default(), true).unwrap();
    }
    config.pose.pipe = 1.;
    shop.pose(&config);
    let raised = shop.map.nodes().iter().copied().find(|&n| shop.map.name(n) == "pipe03RotX").unwrap();
    assert_eq!(shop.map.shown_transform(raised).rotation_deg.x, 22.);
    let image = shop.render(&device, &queue, &IconOptions::preset(IconKind::Mod), 1024).unwrap().resize(512);
    assert!(image.bounds().is_some());
    if let Some(path) = std::env::var_os("BETTERGE_ICON_PROOF") {
        let path = PathBuf::from(path).with_file_name("icon-jaguar.png");
        let pixels = image.over(&base_mod_icon(512).unwrap()).to_rgba8();
        scene::icon::write_files(&[(path, encode::png(512, 512, &pixels).unwrap())], &PathConfig::default(), true).unwrap();
    }
}
