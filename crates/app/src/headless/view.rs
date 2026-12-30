//! Camera and picking are session state only. No scene camera is inserted or moved.
use super::{
    gpu::{Gpu, Prepared},
    scene::resolve,
    Result,
};
use crate::{
    app::{capture, spatial},
    camera::EditorCamera,
};
use render::glam::{Vec2, Vec3};
use scene::{MapDocument, NodeId};
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub struct View {
    camera: EditorCamera,
    size: [u32; 2],
}

fn number(args: &Value, key: &str, min: f32, max: f32) -> Result<Option<f32>> {
    let Some(value) = args.get(key) else { return Ok(None) };
    let x = value.as_f64().ok_or_else(|| format!("Expected number: {key}"))? as f32;
    if !(min..=max).contains(&x) {
        return Err(format!("Expected {key} in {min}..{max}").into());
    }
    Ok(Some(x))
}

impl View {
    pub fn from_args(prev: Option<Self>, scene: &Prepared, map: &MapDocument, args: &Value, max: u32) -> Result<Self> {
        let size = match args.get("size") {
            Some(s) => serde_json::from_value::<[u32; 2]>(s.clone())?,
            None => prev.map_or([1280, 720], |v| v.size),
        };
        if !size.iter().all(|n| (128..=max).contains(n)) {
            return Err(format!("Expected width and height in 128..{max}").into());
        }
        let aspect = size[0] as f32 / size[1] as f32;
        let reset = prev.is_none() || args["reset"] == true;
        let mut c = if reset {
            EditorCamera::default()
        } else {
            prev.unwrap().camera
        };
        let terrain = scene.scene.terrain();
        let mut overview = args["overview"] == true;
        let mut focus = None;
        if reset {
            if let Some(n) = map.persp_camera().filter(|_| terrain.is_some()) {
                c.read_projection(map, n);
                let local = map.local_transform(n);
                c.set_from_persp(local.translation, local.rotation_deg);
            } else if terrain.is_some() {
                overview = args.get("camera").is_none() && args.get("node").is_none();
            } else {
                focus = scene.sync.bounds_of(map, &map.roots());
            }
        }
        let target = args.get("node").or_else(|| args.get("stableId"));
        if args["overview"] == true && (target.is_some() || args.get("camera").is_some() || args.get("lookAt").is_some()) {
            return Err("overview cannot be combined with node, camera or lookAt".into());
        }
        if let Some(key) = target {
            let node = resolve(map, key)?;
            focus = Some(scene.sync.bounds_of(map, &[node]).ok_or("No node bounds")?);
            overview = false;
            c.orthographic = false;
        }
        if args.get("camera").is_some() {
            let [x, y, z, yaw, pitch] = spatial::vector(args, "camera")?;
            if !(-90.0..=90.0).contains(&pitch) {
                return Err("Expected pitch in -90..90".into());
            }
            c.position = Vec3::new(x, y, z);
            c.yaw = yaw.to_radians();
            c.pitch = pitch.to_radians();
            c.roll = 0.;
            c.orthographic = false;
            if target.is_none() {
                focus = None;
            }
        }
        if let Some(fov) = number(args, "fov", 5., 150.)? {
            c.fov_y = fov.to_radians();
        }
        if overview {
            let t = terrain.ok_or("Overview requires terrain")?;
            c.position = t.model.transform_point3(Vec3::Y * (t.height_scale + 100.));
            c.yaw = 0.;
            c.pitch = -std::f32::consts::FRAC_PI_2;
            c.roll = 0.;
            c.orthographic = true;
            c.ortho_height = (t.height as f32 - 1.).max((t.width as f32 - 1.) / aspect) * t.units_per_pixel;
            c.far = c.far.max(t.height_scale + 200.);
        } else if let Some(b) = focus {
            c.focus(b.truncate(), b.w / aspect.min(1.));
            c.far = c.far.max(c.orbit_distance + b.w + 10.);
        }
        if args.get("lookAt").is_some() {
            if target.is_some() {
                return Err("Use either node or lookAt".into());
            }
            let point = Vec3::from(spatial::vector::<3>(args, "lookAt")?);
            if point.distance(c.position) < 1e-5 {
                return Err("Camera and target coincide".into());
            }
            c.look_at(c.position, point);
        }
        if let Some(height) = number(args, "orthoHeight", 0.01, 65535.)? {
            c.orthographic = true;
            c.ortho_height = height;
        }
        if !c.position.is_finite() || !(c.proj(aspect) * c.view()).is_finite() {
            return Err("Invalid camera transform".into());
        }
        Ok(Self { camera: c, size })
    }

    pub fn info(&self) -> Value {
        let c = &self.camera;
        json!({"camera":[c.position.x,c.position.y,c.position.z,c.yaw.to_degrees(),c.pitch.to_degrees()],
            "fov":c.fov_y.to_degrees(),"orthoHeight":c.orthographic.then_some(c.ortho_height),"size":self.size})
    }

    fn hit(&self, s: &Prepared, map: &MapDocument, x: f32, y: f32) -> Option<(Option<NodeId>, Vec3)> {
        let [w, h] = self.size.map(|n| n as f32);
        let ray = self
            .camera
            .ray(Vec2::new(2. * (x + 0.5) / w - 1., 1. - 2. * (y + 0.5) / h), w / h);
        let mesh = crate::picking::pick(map, &s.sync, Some(&s.refs), &ray, self.camera.position, true);
        let ground = s.scene.terrain().and_then(|t| crate::field_overlay::ray_terrain(t, &ray));
        if let Some(g) = ground.filter(|p| mesh.is_none_or(|(_, d)| p.distance(ray.origin) < d)) {
            return Some((None, g));
        }
        mesh.map(|(n, d)| (Some(n), ray.origin + ray.dir * d))
    }

    pub fn pick(&self, s: &Prepared, map: &MapDocument, args: &Value) -> Result<Value> {
        let [x, y]: [u32; 2] = serde_json::from_value(args["pixel"].clone())?;
        if x >= self.size[0] || y >= self.size[1] {
            return Err("Pixel outside image".into());
        }
        let hit = self.hit(s, map, x as f32, y as f32).map(|(n, pos)| {
            json!({"position":pos.to_array(),"terrain":n.is_none(),
            "object":n.map(|id|object(map,id))})
        });
        Ok(json!({"hit":hit,"pixel":[x,y]}))
    }

    pub fn screenshot(&self, gpu: &Gpu, s: &mut Prepared, map: &MapDocument, args: &Value) -> Result<(egui::ColorImage, Value)> {
        let time = number(args, "time", 0., 86400.)?.unwrap_or_default();
        let mut image = capture::draw(&mut s.scene, &gpu.device, &gpu.queue, &self.camera, time, self.size)?;
        let mut labels = Vec::new();
        if args["ids"] == true {
            let visible = spatial::sample_visible(self.size, |x, y| self.hit(s, map, x, y).and_then(|(n, _)| n));
            let mut used = Vec::new();
            for (n, pos, _) in visible {
                let id = labels.len() + 1;
                if capture::label(&mut image, pos, id, &mut used) {
                    labels.push(json!({"label":id,"object":object(map,n),"pixel":pos}));
                    if id >= 60 {
                        break;
                    }
                }
            }
        }
        let mut result = self.info();
        result["labels"] = json!(labels);
        let refs = s.refs.stats();
        let stats = s.scene.stats();
        result["render"] = json!({"adapter":gpu.adapter,"triangles":stats.triangles,"instances":stats.visible_instances,
            "terrainChunks":stats.terrain_chunks,"textures":s.stats.loaded,"missingTextures":s.stats.missing+s.stats.failed,
            "textured":s.scene.texture_caps().bindless,"references":refs.loaded,"missingReferences":refs.failed+refs.missing});
        Ok((image, result))
    }
}

fn object(map: &MapDocument, n: NodeId) -> Value {
    json!({"stableId":map.stable_id(n),"nodeId":map.node_id_attr(n),"name":map.name(n),"tag":map.tag(n)})
}

pub fn save_png(path: &std::path::Path, image: &egui::ColorImage) -> Result<()> {
    use std::io::Write;
    let [w, h] = image.size;
    let rgb: Vec<_> = image.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header()?.write_image_data(&rgb)?;
    let mut f = std::fs::File::create_new(path)?;
    if let Err(e) = f.write_all(&bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}
