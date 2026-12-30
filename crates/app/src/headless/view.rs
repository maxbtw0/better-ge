//! Camera and picking are session state only. No scene camera is inserted or moved.
use super::{
    gpu::{Gpu, Prepared},
    objects::Frame,
    scene::resolve,
    Result,
};
use crate::{
    app::{capture, spatial},
    camera::EditorCamera,
};
use render::glam::Vec3;
use scene::MapDocument;
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub camera: EditorCamera,
    pub size: [u32; 2],
    pub time: f32,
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
        if reset && scene.region.is_some() && terrain.is_some() && args.get("camera").is_none() && args.get("lookAt").is_none() {
            overview = true;
        }
        let target = args.get("node").or_else(|| args.get("stableId"));
        if args.get("detail").is_some() && (target.is_some() || args.get("highlight").is_some()) {
            return Err("Use detail alone instead of node or highlight".into());
        }
        let target = target.or_else(|| args.get("detail"));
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
            if let Some(super::space::Region([x, z, r])) = scene.region {
                c.position.x = x;
                c.position.z = z;
                c.ortho_height = 2. * r / aspect.min(1.);
            }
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
        let time = number(args, "time", 0., 86400.)?.unwrap_or_else(|| prev.map_or(0., |v| v.time));
        Ok(Self { camera: c, size, time })
    }

    pub fn info(&self) -> Value {
        let c = &self.camera;
        json!({"camera":[c.position.x,c.position.y,c.position.z,c.yaw.to_degrees(),c.pitch.to_degrees()],
            "fov":c.fov_y.to_degrees(),"orthoHeight":c.orthographic.then_some(c.ortho_height),"size":self.size,"time":self.time})
    }

    fn frame<'a>(&self, gpu: &Gpu, s: &'a mut Prepared, prepared: bool) -> Result<&'a Frame> {
        if s.pixels.as_ref().is_none_or(|f| f.view != *self) {
            s.pixels = None;
            if !prepared {
                let [w, h] = self.size;
                s.scene.viewport_height = h;
                s.scene
                    .prepare(&gpu.device, &gpu.queue, &self.camera.params(w as f32 / h as f32), self.time);
            }
            let pixels = s.scene.read_object_ids(&gpu.device, &gpu.queue, self.size)?;
            s.pixels = Some(Frame::new(*self, pixels, &s.sync.slot_node));
        }
        Ok(s.pixels.as_ref().unwrap())
    }

    pub fn pick(&self, gpu: &Gpu, s: &mut Prepared, map: &MapDocument, args: &Value) -> Result<Value> {
        let [x, y]: [u32; 2] = serde_json::from_value(args["pixel"].clone())?;
        if x >= self.size[0] || y >= self.size[1] {
            return Err("Pixel outside image".into());
        }
        Ok(self.frame(gpu, s, false)?.pick(map, x, y))
    }

    pub fn visible(&self, gpu: &Gpu, s: &mut Prepared, map: &MapDocument, args: &Value) -> Result<Value> {
        self.frame(gpu, s, false)?.list(map, args)
    }

    pub fn orbit(&self, index: usize, count: usize) -> Self {
        let mut v = *self;
        let c = &mut v.camera;
        let pivot = c.position + c.forward() * c.orbit_distance;
        c.yaw += std::f32::consts::TAU * index as f32 / count as f32;
        c.position = pivot - c.forward() * c.orbit_distance;
        v
    }

    pub fn best_view(&self, gpu: &Gpu, s: &mut Prepared, map: &MapDocument, args: &Value) -> Result<(Self, Value)> {
        let key = args
            .get("node")
            .or_else(|| args.get("detail"))
            .or_else(|| args.get("stableId"))
            .ok_or("autoView requires node or detail")?;
        let n = resolve(map, key)?;
        let pivot = self.camera.position + self.camera.forward() * self.camera.orbit_distance;
        let mut best = None;
        let mut scores = Vec::new();
        let scale = 320.0 / (self.size[0].max(self.size[1]) as f32);
        for i in 0..8 {
            let mut candidate = self.orbit(i, 8);
            let cam = &mut candidate.camera;
            cam.pitch = if i % 2 == 0 { -0.33 } else { -0.68 };
            cam.roll = 0.;
            cam.position = pivot - cam.forward() * cam.orbit_distance;
            let mut preview = candidate;
            preview.size = self.size.map(|v| (v as f32 * scale).round().max(1.) as u32);
            let score = preview.frame(gpu, s, false)?.coverage(map, n);
            scores.push(score);
            if score > 0 && best.as_ref().is_none_or(|(old, _)| score > *old) {
                best = Some((score, candidate));
            }
        }
        let (_, v) = best.ok_or("Target not visible from the eight tested directions")?;
        Ok((v, json!(scores)))
    }

    pub fn screenshot(&self, gpu: &Gpu, s: &mut Prepared, map: &MapDocument, args: &Value) -> Result<(egui::ColorImage, Value)> {
        let mode = args["mode"].as_str().unwrap_or("color");
        if !matches!(mode, "color" | "objects" | "semantic" | "depth") {
            return Err("Expected color, objects, semantic or depth".into());
        }
        let mut result = self.info();
        let cached = s.color.as_ref().is_some_and(|(v, _)| v == self);
        let mut image = if mode == "color" {
            if !cached {
                let image = capture::draw(&mut s.scene, &gpu.device, &gpu.queue, &self.camera, self.time, self.size)?;
                s.color = Some((*self, image));
            }
            s.color.as_ref().unwrap().1.clone()
        } else {
            self.frame(gpu, s, false)?.diagnostic(map, mode, args, &mut result)?
        };
        result["mode"] = json!(mode);
        result["cached"] = json!(mode == "color" && cached);
        if args["ids"] == true || ["highlight", "category", "detail"].iter().any(|k| args.get(k).is_some()) {
            self.frame(gpu, s, mode == "color" && !cached)?
                .annotate(map, args, &mut image, &mut result)?;
        } else {
            result["labels"] = json!([]);
        }
        let refs = s.refs.stats();
        let stats = s.scene.stats();
        result["render"] = json!({"adapter":gpu.adapter,"triangles":stats.triangles,"instances":stats.visible_instances,
            "terrainChunks":stats.terrain_chunks,"textures":s.stats.loaded,"missingTextures":s.stats.missing+s.stats.failed,
            "textured":s.scene.texture_caps().bindless,"references":refs.loaded,"missingReferences":refs.failed+refs.missing});
        Ok((image, result))
    }
}

pub fn png_bytes(image: &egui::ColorImage) -> Result<Vec<u8>> {
    let [w, h] = image.size;
    let rgb: Vec<_> = image.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(bytes)
}

pub fn save_png(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create_new(path)?;
    if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}
