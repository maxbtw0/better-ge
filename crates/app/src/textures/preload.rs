//! Profile beschreiben nur die benötigte Variante und Texturbelegung.
//! Quellen, Includes und Programm werden mit dem normalen ShaderCache geprüft.
use super::*;
use render::shader_disk::{digest, Entry};

const SHADERS: &str = "$data/shaders/";
const PLACEABLE: &str = "$data/shaders/placeableShader.xml";
const RECENT: usize = 96;
type Program = Arc<render::gsl::Program>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) struct Profile(String, Option<String>, bool, String, Vec<String>);

impl Profile {
    pub(super) fn from_material(ms: &MaterialShader) -> Option<Self> {
        let r = ms.resolved.as_ref()?;
        let file = format!("{SHADERS}{}", ms.path.file_name()?.to_str()?);
        let mut maps = String::new();
        let mut bound = Vec::new();
        if file != PLACEABLE {
            for (ch, yes) in [
                ('A', ms.maps.albedo),
                ('N', ms.maps.normal),
                ('G', ms.maps.gloss),
                ('E', ms.maps.emissive),
            ] {
                if yes {
                    maps.push(ch)
                }
            }
            if let Some([bump, coeff]) = ms.maps.refraction {
                maps += &format!("R{bump}:{coeff}");
            }
            bound = r
                .maps
                .iter()
                .filter(|x| x.default_filename.is_none() && x.file_id.is_some())
                .map(|x| x.name.clone())
                .collect();
        }
        Some(Self(
            file,
            r.variation.clone(),
            r.defines.iter().any(|d| d == "ALPHA_BLENDED"),
            maps,
            bound,
        ))
    }

    fn program(&self, cache: &ShaderCache, paths: &scene::PathConfig) -> Option<Program> {
        let Self(filename, variation, alpha, maps, bound) = self;
        if !filename.starts_with(SHADERS) {
            return None;
        }
        let data = |s: &str| paths.resolve(Path::new(""), s);
        let path = data(filename);
        let xml = cache.get(&path)?;
        let custom_maps = bound
            .iter()
            .map(|name| (name.clone(), 1))
            .collect::<Vec<_>>();
        let resolved = shader_xml::resolve(
            &xml,
            &MaterialShaderInput {
                variation: variation.as_deref(),
                parameters: &[],
                custom_maps: &custom_maps,
                alpha_blending: *alpha,
            },
        );
        let ms = MaterialShader {
            path,
            filename: filename.clone(),
            family: ShaderFamily::from_filename(filename),
            xml: Some(xml),
            resolved: Some(resolved),
            maps: render::gslc::MaterialInput {
                albedo: maps.contains('A'),
                normal: maps.contains('N'),
                gloss: maps.contains('G'),
                emissive: maps.contains('E'),
                refraction: maps.split_once('R').and_then(|x| x.1.split_once(':')).and_then(|(b, c)| Some([b.parse().ok()?, c.parse().ok()?])),
            },
        };
        cache
            .render(&ms, &data)
            .gsl_program
            .map(|b| b.program)
            .filter(|p| p.disk_key.is_some())
    }
}

fn history() -> Option<Entry> {
    Entry::new("profiles", digest(b"used-v1"))
}
fn previous() -> Vec<Profile> {
    history()
        .and_then(|e| e.read())
        .and_then(|b| serde_json::from_slice::<Vec<Profile>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .take(RECENT)
        .collect()
}

#[derive(Default)]
pub(super) struct History {
    profiles: Vec<Profile>,
    dirty: bool,
}
impl History {
    pub(super) fn note(&mut self, ms: &MaterialShader) {
        let Some(p) = Profile::from_material(ms) else {
            return;
        };
        if self.profiles.contains(&p) {
            return;
        }
        self.profiles.insert(0, p);
        self.profiles.truncate(RECENT);
        self.dirty = true;
    }

    pub(super) fn save(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let old = previous();
        for p in &old {
            if self.profiles.len() >= RECENT {
                break;
            }
            if !self.profiles.contains(p) {
                self.profiles.push(p.clone())
            }
        }
        if self.profiles != old {
            if let (Some(entry), Ok(data)) = (history(), serde_json::to_vec(&self.profiles)) {
                entry.write(&data);
            }
        }
    }
}

fn profiles() -> Vec<Profile> {
    let mut list = previous();
    let mut seen: HashSet<_> = list.iter().cloned().collect();
    for row in include_str!("shader-profiles.jsonl").lines() {
        let p: Profile = serde_json::from_str(row).expect("eingebautes Shaderprofil");
        if seen.insert(p.clone()) {
            list.push(p)
        }
    }
    list
}

pub struct Preload {
    rx: Receiver<Program>,
    started: Instant,
    count: usize,
}

impl Preload {
    pub fn start(paths: scene::PathConfig, ctx: eframe::egui::Context) -> Option<Self> {
        if !render::shader_disk::enabled() {
            return None;
        }
        let (tx, rx) = sync_channel(16);
        std::thread::Builder::new()
            .name("basegame-shaders".into())
            .spawn(move || {
                let cache = ShaderCache::default();
                for profile in profiles() {
                    if let Some(program) = profile.program(&cache, &paths) {
                        if tx.send(program).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
                drop(tx);
                ctx.request_repaint();
            })
            .ok()?;
        Some(Self {
            rx,
            started: Instant::now(),
            count: 0,
        })
    }

    pub fn pump(
        &mut self,
        renderer: &mut SceneRenderer,
        device: &render::wgpu::Device,
        queue: &render::wgpu::Queue,
    ) -> bool {
        let mut batch = Vec::new();
        let done = loop {
            match self.rx.try_recv() {
                Ok(p) => batch.push(p),
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        if !batch.is_empty() {
            self.count += batch.len();
            renderer.preload_shaders(device, queue, batch);
        }
        if done && !renderer.shader_jobs_running() {
            tracing::info!(
                "{}", t!("Shader preparation finished: {} profiles in {:.2} s",
                self.count,
                self.started.elapsed().as_secs_f32()
            ));
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const VEHICLE: &str = "$data/shaders/vehicleShader.xml";
    #[test]
    fn catalog_has_unique_profiles_for_both_supported_shaders() {
        let rows: Vec<Profile> = include_str!("shader-profiles.jsonl")
            .lines()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        assert_eq!(rows.iter().collect::<HashSet<_>>().len(), rows.len());
        assert_eq!(rows.iter().filter(|r| r.0 == VEHICLE).count(), 51);
        assert_eq!(rows.iter().filter(|r| r.0 == PLACEABLE).count(), 31);
    }

    #[test]
    #[ignore = "FS25, eigener Prozess, GPU und lokaler Testcache"]
    fn preloaded_shader_switch_gpu() {
        use render::{glam::Mat4, wgpu};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/preload-test");
        render::shader_disk::enable(root, "test");
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let mut desc = wgpu::DeviceDescriptor::default();
        render::request_texture_features(adapter.features(), &adapter.limits(), &mut desc);
        desc.required_features |= adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
        let mut renderer = SceneRenderer::new(&device, &queue, Default::default());
        let paths = scene::PathConfig::default();
        let profiles = profiles();
        let cache = ShaderCache::default();
        let start = Instant::now();
        let programs = profiles
            .iter()
            .map(|p| p.program(&cache, &paths).unwrap_or_else(|| panic!("{p:?}")))
            .collect();
        renderer.preload_shaders(&device, &queue, programs);
        assert!(!renderer.shaders_pending(), "Vorladen blockiert Dokument");
        renderer.wait_for_shaders(&device, &queue);
        assert!(!renderer.shader_jobs_running());
        eprintln!(
            "Vorbereitung {:?} {:.3}s {}",
            adapter.get_info().backend,
            start.elapsed().as_secs_f64(),
            render::shader_disk::report()
        );
        let mut batch = render::GeometryBatch::default();
        batch.push_mesh(
            &[[-4., 0., 0.], [4., 0., 0.], [0., 6., 0.]],
            None,
            Some(&[[0., 0.], [1., 0.], [0.5, 1.]]),
            Some(&[[1., 0., 0., 1.]; 3]),
            &[0, 1, 2],
            &[render::MeshPart {
                first_index: 0,
                index_count: 3,
                base_vertex: 0,
            }],
        );
        renderer.set_geometry(&device, &queue, &batch);
        let mut inst = render::SceneInstance::new(render::MeshId(0), Mat4::IDENTITY);
        inst.double_sided = true;
        renderer.set_scene_instances(&[inst]);
        let mut target =
            render::target::RenderTarget::new(&device, [640, 360], renderer.config().sample_count);
        let mut times = Vec::new();
        let cache = ShaderCache::default();
        for p in profiles.iter().rev() {
            let t = Instant::now();
            let program = p.program(&cache, &paths).unwrap();
            let material = MaterialDesc {
                blend: p.2,
                gsl_program: Some(render::gsl::Binding {
                    program,
                    params: [[0.0; 4]; render::gslc::MAX_PARAMS],
                    textures: vec![],
                }),
                ..Default::default()
            };
            renderer.set_materials(&device, &queue, &[material]);
            assert!(!renderer.shaders_pending(), "erneuter Bau für {p:?}");
            assert_eq!(renderer.rejected_gsl_programs(), 0, "{p:?}");
            renderer.prepare(&device, &queue, &Default::default(), 0.);
            let mut encoder = device.create_command_encoder(&Default::default());
            renderer.render(&device, &mut encoder, &mut target);
            queue.submit([encoder.finish()]);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1000.);
        }
        times.sort_by(f64::total_cmp);
        eprintln!(
            "{} Wechsel: Median {:.2} ms, P95 {:.2} ms, Max {:.2} ms",
            times.len(),
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times.last().unwrap()
        );
    }
}
