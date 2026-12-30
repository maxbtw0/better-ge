//! One offscreen device per process and at most one resident GPU scene.
use super::Result;
use super::{
    space::{Region, Selection},
    view::View,
};
use crate::{
    foliage::FoliageState,
    references::RefLibrary,
    render_sync::{self, RenderSync},
    terrain_tex::TerrainTexState,
    textures::{TexStats, TextureManager},
};
use render::{wgpu, SceneRenderer};
use scene::MapDocument;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: String,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("No GPU available for offscreen rendering: {e}"))?;
        let info = adapter.get_info();
        let mut desc = wgpu::DeviceDescriptor::default();
        render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
        desc.required_features |= adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
        let (device, queue) = pollster::block_on(adapter.request_device(&desc))?;
        Ok(Self {
            device,
            queue,
            adapter: format!("{} ({:?})", info.name, info.backend),
        })
    }
}

pub struct Prepared {
    pub color: Option<(View, egui::ColorImage)>,
    pub region: Option<Region>,
    selection: Option<Selection>,
    pub pixels: Option<super::objects::Frame>,
    pub document: u64,
    pub scene: SceneRenderer,
    pub sync: RenderSync,
    pub refs: RefLibrary,
    pub stats: TexStats,
    table: render_sync::MeshTable,
    content: u64,
    revision: u64,
    preview: scene::environment::Preview,
}

impl Prepared {
    pub fn load(gpu: &Gpu, document: u64, map: &mut MapDocument, region: Option<Region>) -> Result<Self> {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let mut scene = SceneRenderer::new(device, queue, Default::default());
        let terrain = crate::loader::load_terrain(map)?;
        let mut layers = TerrainTexState::start(map, || {});
        let mut foliage = FoliageState::start(map, || {});
        let selection = region.map(|r| Selection::new(map, r));
        let (geometry, table) = match &selection {
            None => render_sync::build_geometry(map),
            Some(s) => render_sync::build_geometry_for(map, &s.shapes.iter().copied().collect::<Vec<_>>()),
        };
        scene.set_geometry(device, queue, &geometry);
        drop(geometry);
        let workers = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .saturating_sub(2)
            .clamp(1, 8);
        let mut refs = RefLibrary::new(map.path_config().clone(), workers, Arc::new(|| {}));
        if let Some(s) = &selection {
            refs.request_nodes(map, s.nodes.iter().copied());
        } else {
            refs.request_map(map);
        }
        let deadline = Instant::now() + Duration::from_secs(180);
        let wait = || -> Result<()> {
            if Instant::now() > deadline {
                return Err("Timed out loading render assets".into());
            }
            std::thread::sleep(Duration::from_millis(2));
            Ok(())
        };
        let mut plants = None;
        // The foliage loader can add further geometry files to the reference library.
        loop {
            let (desc, _) = foliage.pump(&mut refs, render_sync::reference_material_base(map));
            if let Some(desc) = desc {
                plants = Some(desc);
            }
            if refs.pending() > 0 {
                if refs.pump(&mut |b| scene.append_geometry(device, queue, b), 96 << 20) > 0 {
                    queue.submit([]);
                    device.poll(wgpu::PollType::Poll)?;
                }
            }
            if !foliage.busy && refs.pending() == 0 {
                break;
            }
            wait()?;
        }
        scene.set_terrain(device, queue, terrain);
        let sync = Self::instances(gpu, map, &table, &refs, &mut scene, selection.as_ref());
        if let (Some(t), Some(mut plants)) = (scene.terrain(), plants) {
            plants.terrain_size = (t.width.max(t.height) - 1) as f32 * t.units_per_pixel;
            scene.set_foliage(Some(plants));
            scene.set_foliage_groups(foliage.groups);
        }
        if let Ok(bytes) = std::fs::read(map.path_config().data_dir.join("shared/default_env.dds")) {
            if let Ok(cube) = render::assets::dds::cube_map(&bytes) {
                let _ = scene.set_environment(device, queue, Some(&cube));
            }
        }
        // Unlike the viewport, a single frame cannot stream progressively.
        let max_side = if scene.terrain().is_some() { 512 } else { 2048 };
        let mut textures = TextureManager::new(scene.texture_caps(), max_side, Arc::new(|| {}));
        textures.request_map_materials(map, |id| selection.as_ref().is_none_or(|s| s.materials.contains(&id)));
        textures.request_refs(&refs, &|s| map.resolve_path(s));
        if let Some(l) = &layers.layers {
            textures.request_paths(crate::terrain_tex::layer_texture_keys(l));
        }
        while !textures.is_idle() {
            if textures.pump(device, queue, &mut scene, false) {
                // With no viewport redraw there is no implicit submission of pending uploads.
                queue.submit([]);
                device.poll(wgpu::PollType::Poll)?;
            }
            wait()?;
        }
        let fallback = layers.fallback_index("");
        let mut first = true;
        loop {
            layers.pump(device, queue, &mut scene, map, Some(&textures), fallback, first);
            first = false;
            if !layers.busy() {
                break;
            }
            wait()?;
        }
        textures.sync_materials(map, &refs, &mut scene, device, queue);
        scene.wait_for_shaders(device, queue);
        Ok(Self {
            region,
            selection,
            color: None,
            pixels: None,
            document,
            scene,
            sync,
            refs,
            stats: textures.stats(),
            content: map.content_revision(),
            revision: map.revision(),
            preview: map.environment().preview.clone(),
            table,
        })
    }

    pub fn reusable(&self, document: u64, map: &MapDocument, region: Option<Region>) -> bool {
        self.document == document
            && self.content == map.content_revision()
            && region == self.region
            && (self.revision == map.revision()
                || region.is_none_or(|r| {
                    self.selection
                        .as_ref()
                        .is_some_and(|s| s.nodes == Selection::new(map, r).nodes)
                }))
    }

    // Pose-only edits, undo and preview changes keep geometry, textures and shaders resident.
    pub fn refresh(&mut self, gpu: &Gpu, map: &MapDocument) {
        if self.revision != map.revision() || self.preview != map.environment().preview {
            self.pixels = None;
            self.color = None;
            self.sync = Self::instances(gpu, map, &self.table, &self.refs, &mut self.scene, self.selection.as_ref());
            self.revision = map.revision();
            self.preview = map.environment().preview.clone();
        }
    }

    fn instances(
        gpu: &Gpu,
        map: &MapDocument,
        table: &render_sync::MeshTable,
        refs: &RefLibrary,
        scene: &mut SceneRenderer,
        selection: Option<&Selection>,
    ) -> RenderSync {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let mut sync = RenderSync::extract_filtered(map, table, Some(refs), |n| selection.is_none_or(|s| s.nodes.contains(&n)));
        let mut skin = crate::skinning::Skinning::new(map, table);
        for n in skin.affected(map, table, &Default::default(), true) {
            if let Some(d) = skin.deform(map, table, n) {
                crate::app::upload_skin(scene, queue, table, &d);
                sync.set_skinned(n, Some(d.positions), d.sphere);
            }
        }
        if let Some(n) = sync.terrain {
            if let Some(m) = map.world_matrix(n) {
                scene.set_terrain_transform(queue, m, map.is_visible(n));
            }
        }
        let decals = crate::terrain_decals::build(map, &mut sync, Some(refs), scene.terrain());
        sync.apply_decal_visibility(scene.terrain().is_some(), true);
        scene.set_terrain_decals(device, &decals);
        drop(decals);
        let mut lights = map.scene_lights();
        let env = map.environment();
        if env.preview.enabled {
            let mask = Some(env.conditions());
            lights
                .local
                .retain(|l| render_sync::condition(map, l.node, mask) == render_sync::Condition::Met);
            sync.set_conditions(map, mask);
        }
        scene.set_scene_instances(&sync.instances);
        scene.lights = Arc::new(crate::app::apply_lighting(&mut scene.settings, &lights));
        if scene.terrain().is_none() {
            scene.settings.background = render::Background::Grey;
        }
        sync
    }
}
