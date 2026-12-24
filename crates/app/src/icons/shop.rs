//! Eigenständige Shop-Szene aus der gespeicherten I3D und der Standardkonfiguration der XML.
use super::*;
use crate::{presets, references::RefLibrary, render_sync, textures::TextureManager};
use i3dxml::Document;
use render::{
    glam::{Mat4, Vec3},
    wgpu::{Device, Queue},
    SceneRenderer,
};
use scene::{icon::IconFile, Command, MapDocument, Transform};
use std::{path::Path, sync::Arc};

fn read(path: &Path) -> Result<Document, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Document::from_xml_bytes(&bytes).map_err(|e| e.to_string())
}

fn active(doc: &Document, mut n: NodeId) -> bool {
    while let Some(p) = doc.parent(n) {
        let tag = doc.tag(n);
        if tag.ends_with("Configuration") {
            let mut items = doc.children(p).filter(|&i| doc.tag(i) == tag);
            let default = doc.children(p).filter(|&i| doc.tag(i) == tag).find(|&i| doc.get_raw(i, "isDefault") == Some("true")).or_else(|| items.next());
            if default != Some(n) {
                return false;
            }
        }
        n = p;
    }
    true
}

fn attach(map: &mut MapDocument, path: &Path, part: Option<&str>, world: Mat4) -> Result<(), String> {
    let nodes = map.import_icon_part(path, part).map_err(|e| format!("{}: {e}", path.display()))?;
    for node in nodes {
        let transform = Transform::from_matrix(&(world * map.local_transform(node).matrix()));
        map.execute(Command::SetTransform { node, transform }).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn paint(map: &mut MapDocument, library: &presets::Library, name: &str, ids: Vec<u32>) -> Result<(), String> {
    let brand = library.brand(name);
    let source = library.template(name);
    if brand.is_none() && source.is_none() {
        return Ok(());
    }
    for id in ids {
        let Some(m) = map.material(id) else { continue };
        let src = source.map(presets::Source::Template).unwrap_or(presets::Source::ColorOnly);
        let patch = presets::Patch::new(map, m, src, brand, presets::Parts { color: true, surface: false, detail: false, replace_base: false });
        patch.apply(map, id).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn assemble(map: &mut MapDocument, file: &IconFile) -> Result<std::collections::HashSet<NodeId>, String> {
    let mut hidden_refs = std::collections::HashSet::new();
    let xml = read(&file.xml)?;
    let paths = map.path_config().clone();
    let resolve = |path: &Path, s: &str| paths.resolve(path.parent().unwrap_or(Path::new("")), s);
    let mappings: std::collections::HashMap<_, _> = xml.iter_tag("i3dMapping").filter_map(|n| Some((xml.get_raw(n, "id")?, xml.get_raw(n, "node")?))).collect();
    let lookup = |map: &MapDocument, s: &str| map.node_by_index_path(mappings.get(s).copied().unwrap_or(s));
    // Erst inaktive Varianten ausschalten, dann die aktive anwenden.
    for enabled in [false, true] {
        for n in xml.iter_tag("objectChange").filter(|&n| active(&xml, n) == enabled) {
            let Some(node) = xml.get_raw(n, "node").and_then(|s| lookup(map, s)) else { continue };
            let Some(value) = xml.get_raw(n, if enabled { "visibilityActive" } else { "visibilityInactive" }) else { continue };
            let visible = matches!(value, "true" | "1");
            if map.kind(node) == scene::NodeKind::ReferenceNode {
                // Referenzen sind schreibgeschützt. Erst ihre gezeichneten Instanzen ausblenden.
                if visible {
                    hidden_refs.remove(&node);
                } else {
                    hidden_refs.insert(node);
                }
            } else {
                map.execute(Command::SetVisibility { node, visible }).map_err(|e| e.to_string())?;
            }
        }
    }
    let library = presets::Library::load(&paths.data_dir);
    for n in xml.iter_tag("material").filter(|&n| active(&xml, n)) {
        let Some(slot) = xml.get_raw(n, "materialSlotName") else { continue };
        let Some(name) = xml.get_raw(n, "materialTemplateName") else { continue };
        let ids = map.materials().iter().filter(|m| m.name == slot).map(|m| m.material_id).collect();
        paint(map, &library, name, ids)?;
    }
    let rims = xml.iter_tag("rimColorConfiguration").find(|&n| active(&xml, n)).and_then(|n| xml.get_raw(n, "materialTemplateName"));
    let catalog =
        xml.iter_tag("wheel").any(|n| xml.get_raw(n, "dimensions").is_some()).then(|| read(&paths.data_dir.join("shared/wheels/wheels.xml"))).transpose()?;
    for n in xml.iter_tag("wheel").filter(|&n| active(&xml, n)) {
        let Some(physics) = xml.find(n, "physics") else { continue };
        let Some(world) =
            ["driveNode", "repr"].into_iter().find_map(|k| xml.get_raw(physics, k).and_then(|s| lookup(map, s)).and_then(|id| map.world_matrix(id)))
        else {
            continue;
        };
        let left = xml.get_raw(n, "isLeft") != Some("false");
        let Some(filename) = xml.get_raw(n, "filename").or_else(|| {
            let dim = xml.get_raw(n, "dimensions")?;
            let cat = catalog.as_ref()?;
            cat.iter_tag("wheel").filter_map(|w| cat.get_raw(w, "filename")).find(|s| Path::new(s).file_stem().is_some_and(|v| v == dim))
        }) else {
            return Err("Reifendimension im Radkatalog nicht gefunden".into());
        };
        let path = resolve(&file.xml, filename);
        let wheel = read(&path)?;
        let Some(default) = wheel.find(wheel.root(), "default") else { continue };
        for tag in ["tire", "outerRim", "innerRim"] {
            let Some(part) = wheel.find(default, tag) else { continue };
            let Some(s) = wheel.get_raw(part, "filename").filter(|s| *s != "-") else { continue };
            let node = wheel.get_raw(part, if left { "nodeLeft" } else { "nodeRight" }).or_else(|| wheel.get_raw(part, "node"));
            let mut pose = world;
            if let Some(size) = wheel.get_raw(part, "widthAndDiam") {
                let mut dims = size.split_whitespace().filter_map(|s| s.parse::<f32>().ok());
                if let (Some(w), Some(d)) = (dims.next(), dims.next()) {
                    pose *= Mat4::from_scale(Vec3::new(w, d, d) * 0.0254);
                }
            }
            if !left && tag == "tire" && wheel.get_raw(part, "nodeLeft") == node {
                pose *= Mat4::from_rotation_y(std::f32::consts::PI);
            }
            let start = map.materials().len();
            attach(map, &resolve(&path, s), node, pose)?;
            if let Some(name) = rims.filter(|_| tag != "tire") {
                let ids = map.materials()[start..].iter().map(|m| m.material_id).collect();
                paint(map, &library, name, ids)?;
            }
        }
    }
    for tag in ["hub", "sharedLight", "sharedPart", "beaconLight"] {
        for n in xml.iter_tag(tag).filter(|&n| active(&xml, n)) {
            let Some(mut world) = xml.get_raw(n, "linkNode").and_then(|s| lookup(map, s)).and_then(|id| map.world_matrix(id)) else { continue };
            let Some(s) = xml.get_raw(n, "filename") else { continue };
            let path = resolve(&file.xml, s);
            if let Some(scale) = xml.get_raw(n, "scale") {
                let dims: Vec<f32> = scale.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if dims.len() == 3 {
                    world *= Mat4::from_scale(Vec3::from_slice(&dims));
                }
            }
            if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("i3d")) {
                attach(map, &path, xml.get_raw(n, "node"), world)?;
            } else {
                let doc = read(&path)?;
                let Some(name) = doc.find(doc.root(), "filename").and_then(|el| doc.element_text(el)) else { continue };
                let side = if xml.get_raw(n, "isLeft") == Some("false") { "right" } else { "left" };
                let part = doc
                    .find(doc.root(), "nodes")
                    .and_then(|el| doc.get_raw(el, side))
                    .or_else(|| doc.find(doc.root(), "rootNode").and_then(|el| doc.get_raw(el, "node")));
                attach(map, &resolve(&path, name.trim()), part, world)?;
            }
        }
    }
    Ok(hidden_refs)
}

pub struct Prepared {
    scene: SceneRenderer,
    target: IconTarget,
    instances: Vec<SceneInstance>,
}
impl Prepared {
    pub fn load(file: &IconFile, paths: PathConfig, device: &Device, queue: &Queue) -> Result<Self, String> {
        let mut map = MapDocument::open_with(&file.source, scene::OpenOptions { paths: paths.clone(), ..Default::default() }).map_err(|e| e.to_string())?;
        let hidden_refs = assemble(&mut map, file)?;
        let mut scene = SceneRenderer::new(device, queue, Default::default());
        let (geometry, table) = render_sync::build_geometry(&map);
        scene.set_geometry(device, queue, &geometry);
        let mut refs = RefLibrary::new(paths.clone(), 0, Arc::new(|| {}));
        refs.request_map(&map);
        refs.load_blocking(&mut |b| scene.append_geometry(device, queue, b));
        let mut sync = render_sync::RenderSync::extract_with(&map, &table, Some(&refs));
        for node in hidden_refs {
            if let Some(&(start, count)) = sync.node_slots.get(&node) {
                for instance in &mut sync.instances[start as usize..(start + count) as usize] {
                    instance.visible = false;
                }
            }
        }
        let instances = sync.instances;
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
        Ok(Self { scene, target, instances })
    }

    pub fn render(&mut self, device: &Device, queue: &Queue, options: &IconOptions, size: u32) -> Option<IconImage> {
        self.scene.render_icon(device, queue, &mut self.target, &self.instances, &view(options, (0.0, 0.0)), size)
    }
}

#[test]
fn explicit_default_wins() {
    let doc=Document::parse(r#"<vehicle><designConfigurations><designConfiguration><objectChange/></designConfiguration><designConfiguration isDefault="true"><objectChange/></designConfiguration></designConfigurations></vehicle>"#).unwrap();
    assert_eq!(doc.iter_tag("objectChange").map(|n| active(&doc, n)).collect::<Vec<_>>(), [false, true]);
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
    let mut shop = Prepared::load(&file, paths, &device, &queue).unwrap();
    let image = shop.render(&device, &queue, &IconOptions::default(), 1024).unwrap().resize(512);
    assert!(image.bounds().is_some());
    let pixels = image.to_rgba8();
    let green = pixels.chunks_exact(4).filter(|p| p[3] > 200 && p[1] > 50 && p[1] > p[0].saturating_add(12) && p[1] > p[2].saturating_add(12)).count();
    if let Some(path) = std::env::var_os("BETTERGE_ICON_PROOF") {
        let path = PathBuf::from(path);
        scene::icon::write_files(&[(path, encode::png(512, 512, &pixels).unwrap())], &PathConfig::default(), true).unwrap();
    }
    assert!(green > 500, "Lack fehlt, nur {green} grüne Pixel");
}
