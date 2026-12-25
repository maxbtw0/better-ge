//! Vorschaubilder für den Asset Browser: das mitgelieferte Shop-Bild oder, wo es fehlt, ein auf der CPU gezeichnetes
//! Bild der i3d (schräg von oben, orthografisch). Dazu die Ausmaße eines Assets für die Anzeige beim Ziehen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use render::assets;
use render::glam::{Mat3, Mat4, Vec2, Vec3};
use scene::PathConfig;

use crate::panels::widgets::Rgba;
use crate::references::{load_ref_file, ref_key, RefFileData};

/// Kantenlänge der Vorschaubilder.
pub const SIZE: usize = 128;
/// Größere Szenen (z. B. eine ganze Map im Asset-Ordner) bekommen kein Bild.
const MAX_TRIANGLES: usize = 1_500_000;
const MAX_NESTING: usize = 4;

/// Shop-Bild, verkleinert auf höchstens [`SIZE`].
pub fn image(path: &Path) -> Option<Rgba> {
    let (w, h, px) = assets::load_rgba(path, SIZE as u32).ok()?;
    let factor = (w.max(h) as usize).div_ceil(SIZE).max(1);
    Some(shrink(w as usize, h as usize, &px, factor))
}

/// Verkleinert um einen ganzzahligen Faktor, Farben nach Deckkraft gewichtet.
fn shrink(w: usize, h: usize, px: &[u8], factor: usize) -> Rgba {
    let (ow, oh) = ((w / factor).max(1), (h / factor).max(1));
    let mut out = Vec::with_capacity(ow * oh * 4);
    for y in 0..oh {
        for x in 0..ow {
            let (mut color, mut alpha, mut n) = ([0u32; 3], 0u32, 0u32);
            for sy in y * factor..((y + 1) * factor).min(h) {
                for sx in x * factor..((x + 1) * factor).min(w) {
                    let p = &px[(sy * w + sx) * 4..][..4];
                    (0..3).for_each(|c| color[c] += p[c] as u32 * p[3] as u32);
                    alpha += p[3] as u32;
                    n += 1;
                }
            }
            out.extend(color.map(|c| c.checked_div(alpha).unwrap_or(0) as u8));
            out.push(alpha.checked_div(n).unwrap_or(0) as u8);
        }
    }
    (ow as u32, oh as u32, out)
}

/// Sichtbare Geometrie einer i3d samt verschachtelter Referenzen.
struct Model {
    files: Vec<RefFileData>,
    /// (Datei, Vorlage, Matrix)
    parts: Vec<(usize, usize, Mat4)>,
}

impl Model {
    fn load(path: &Path, paths: &PathConfig) -> Option<Model> {
        let mut model = Model { files: Vec::new(), parts: Vec::new() };
        let mut known = HashMap::new();
        model.add(path, paths, Mat4::IDENTITY, &mut known, 0);
        let triangles: usize = model.parts.iter().map(|&(f, t, _)| model.range(f, t).index_count as usize / 3).sum();
        (!model.parts.is_empty() && triangles <= MAX_TRIANGLES).then_some(model)
    }

    fn range(&self, file: usize, template: usize) -> render::geometry::MeshRange {
        let f = &self.files[file];
        f.geometry.meshes[f.templates[template].inst.mesh.0 as usize]
    }

    fn add(&mut self, path: &Path, paths: &PathConfig, matrix: Mat4, known: &mut HashMap<String, Option<usize>>, depth: usize) {
        let key = ref_key(path);
        let index = match known.get(&key) {
            Some(i) => *i,
            None => {
                let index = load_ref_file(path, paths).ok().map(|f| {
                    self.files.push(f);
                    self.files.len() - 1
                });
                known.insert(key, index);
                index
            }
        };
        let Some(index) = index else { return };
        let file = &self.files[index];
        // nur die nächste LOD-Stufe, ohne Schatten-Proxys und Projektionen aufs Terrain
        let near = |t: &crate::references::Template| !t.inst.shadow_only && !t.inst.hide_mesh && t.decal.is_none() && t.inst.lod.is_none_or(|l| l.min <= 0.0);
        let parts: Vec<_> = file.templates.iter().enumerate().filter(|(_, t)| near(t)).map(|(i, t)| (index, i, matrix * t.inst.model)).collect();
        let nested = file.nested.clone();
        self.parts.extend(parts);
        if depth < MAX_NESTING {
            for (m, path) in nested {
                self.add(&path, paths, matrix * m, known, depth + 1);
            }
        }
    }

    /// Dreiecke eines Teils als (Weltposition, UV).
    fn triangles(&self, (file, template, matrix): (usize, usize, Mat4)) -> impl Iterator<Item = [(Vec3, Vec2); 3]> + '_ {
        let g = &self.files[file].geometry;
        let r = self.range(file, template);
        g.indices[r.first_index as usize..(r.first_index + r.index_count) as usize].chunks_exact(3).map(move |t| {
            [t[0], t[1], t[2]].map(|i| {
                let v = &g.vertices[(i as i64 + r.base_vertex as i64) as usize];
                (matrix.transform_point3(Vec3::from(v.position)), Vec2::from(v.uv))
            })
        })
    }

    fn bounds(&self) -> Option<(Vec3, Vec3)> {
        scene::math::bounds3(self.parts.iter().flat_map(|&p| self.triangles(p)).flatten().map(|v| v.0).filter(|p| p.is_finite()))
    }
}

/// Ausmaße einer i3d um ihren Ursprung.
pub fn bounds(path: &Path, paths: &PathConfig) -> Option<(Vec3, Vec3)> {
    Model::load(path, paths)?.bounds()
}

/// Zeichnet die i3d mit ihren Diffuse-Texturen.
pub fn render(path: &Path, paths: &PathConfig) -> Option<Rgba> {
    const SS: usize = 2;
    let n = SIZE * SS;
    let model = Model::load(path, paths)?;
    let view = Mat3::from_rotation_x(28f32.to_radians()) * Mat3::from_rotation_y(-35f32.to_radians());
    let finite = |t: &[(Vec3, Vec2); 3]| t.iter().all(|v| v.0.is_finite());
    let (lo, hi) = scene::math::bounds3(model.parts.iter().flat_map(|&p| model.triangles(p)).filter(finite).flatten().map(|v| view * v.0))?;
    let extent = (hi - lo).truncate().max_element().max(1e-4);
    let scale = n as f32 * 0.92 / extent;
    let center = (lo + hi) / 2.0;
    let to_px = |p: Vec3| Vec3::new((p.x - center.x) * scale + n as f32 / 2.0, n as f32 / 2.0 - (p.y - center.y) * scale, p.z);
    let light = Vec3::new(-0.35, 0.75, 0.55).normalize();

    let mut color = vec![0u8; n * n * 4];
    let mut depth = vec![f32::MIN; n * n];
    let mut textures: HashMap<PathBuf, Option<Rgba>> = HashMap::new();
    for &part in &model.parts {
        let file = &model.files[part.0];
        let material = (file.templates[part.1].inst.material as usize).checked_sub(1).and_then(|i| file.materials.get(i));
        let base = material.and_then(|(_, m)| m.diffuse_color).map_or([0.75; 3], |c| [c[0], c[1], c[2]].map(|v| v.clamp(0.0, 1.0).powf(1.0 / 2.2)));
        let texture = material.and_then(|(_, m)| m.diffuse_file).and_then(|id| file.files.get(&id)).and_then(|p| {
            textures.entry(p.clone()).or_insert_with(|| assets::load_rgba(p, 256).ok()).as_ref()
        });
        // Durchscheinendes Glas würde das Innere verdecken
        if material.is_some_and(|(_, m)| m.alpha_blending) && texture.is_none() {
            continue;
        }
        for tri in model.triangles(part).filter(finite) {
            let v = tri.map(|(p, _)| view * p);
            let normal = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
            let normal = if normal.z < 0.0 { -normal } else { normal };
            let shade = 0.45 + 0.65 * normal.dot(light).max(0.0);
            let s = v.map(to_px);
            let area = (s[1] - s[0]).truncate().perp_dot((s[2] - s[0]).truncate());
            if area.abs() < 1e-6 {
                continue;
            }
            let (min, max) = (s[0].min(s[1]).min(s[2]), s[0].max(s[1]).max(s[2]));
            let limit = |v: f32| (v.max(0.0) as usize).min(n - 1);
            for y in limit(min.y)..=limit(max.y) {
                for x in limit(min.x)..=limit(max.x) {
                    let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let edge = |a: Vec3, b: Vec3| (b.truncate() - a.truncate()).perp_dot(p - a.truncate()) / area;
                    let w = [edge(s[1], s[2]), edge(s[2], s[0]), edge(s[0], s[1])];
                    if w.iter().any(|&w| w < 0.0) {
                        continue;
                    }
                    let z = w[0] * s[0].z + w[1] * s[1].z + w[2] * s[2].z;
                    let i = y * n + x;
                    if z <= depth[i] {
                        continue;
                    }
                    let mut rgb = base;
                    if let Some((tw, th, px)) = texture {
                        let uv = tri[0].1 * w[0] + tri[1].1 * w[1] + tri[2].1 * w[2];
                        let at = |v: f32, size: u32| ((v.rem_euclid(1.0) * size as f32) as usize).min(size as usize - 1);
                        let texel = &px[(at(uv.y, *th) * *tw as usize + at(uv.x, *tw)) * 4..][..4];
                        if texel[3] < 96 {
                            continue;
                        }
                        rgb = [0, 1, 2].map(|c| texel[c] as f32 / 255.0);
                    }
                    depth[i] = z;
                    (0..3).for_each(|c| color[i * 4 + c] = ((rgb[c] * shade).min(1.0) * 255.0) as u8);
                    color[i * 4 + 3] = 255;
                }
            }
        }
    }
    color.chunks_exact(4).any(|p| p[3] > 0).then(|| shrink(n, n, &color, SS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::references::tests::{temp_dir, tri_mesh, write_i3d};

    #[test]
    fn shrinking_ignores_the_color_of_transparent_pixels() {
        let px = [200, 100, 0, 255, 0, 0, 0, 0, 200, 100, 0, 255, 0, 0, 0, 0];
        assert_eq!(shrink(2, 2, &px, 2), (1, 1, vec![200, 100, 0, 127]));
    }

    #[test]
    fn models_are_drawn_and_measured_including_references() {
        let dir = temp_dir("preview");
        let shape = |x: f32| format!(r#"<Shape name="t" shapeId="1" translation="{x} 0 0" nodeId="1" materialIds="1"/>"#);
        let material = r#"<Material name="m" materialId="1" diffuseColor="1 0 0 1"/>"#;
        let inner = write_i3d(&dir, "inner", "", material, &shape(0.0), vec![tri_mesh(1, "t")]);
        let outer = write_i3d(
            &dir,
            "outer",
            r#"<File fileId="1" filename="inner.i3d"/>"#,
            material,
            r#"<ReferenceNode name="r" referenceId="1" translation="10 0 0" nodeId="1"/>"#,
            vec![],
        );
        let paths = PathConfig::default();
        let (a, b) = (bounds(&inner, &paths).unwrap(), bounds(&outer, &paths).unwrap());
        assert!((b.0 - a.0 - Vec3::X * 10.0).length() < 1e-4, "{a:?} {b:?}");
        let (w, h, px) = render(&outer, &paths).unwrap();
        assert_eq!((w as usize, h as usize), (SIZE, SIZE));
        let solid = px.chunks_exact(4).filter(|p| p[3] == 255).collect::<Vec<_>>();
        assert!(solid.len() > 100 && solid.iter().all(|p| p[0] > 60 && p[1] == 0), "rotes Dreieck");
        assert!(render(&dir.join("fehlt.i3d"), &paths).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stichprobe durch das Basegame: Bilder lesbar, i3ds ohne Bild zeichenbar.
    #[test]
    #[ignore = "braucht das Basegame"]
    fn basegame_previews_exist() {
        use rayon::prelude::*;
        let paths = PathConfig::default();
        let list = scene::asset_catalog::basegame(&paths);
        let sample: Vec<_> = list.iter().step_by(8).collect();
        let t = std::time::Instant::now();
        let bad: Vec<String> = sample
            .par_iter()
            .filter(|a| a.image.as_deref().and_then(image).or_else(|| render(&a.file, &paths)).is_none())
            .map(|a| a.id())
            .collect();
        println!("{} von {} ohne Bild in {:?}: {bad:#?}", bad.len(), sample.len(), t.elapsed());
        assert!(bad.len() * 20 < sample.len());
    }
}
