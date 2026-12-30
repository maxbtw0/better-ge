//! Diagnostic render passes derived from the exact GPU visibility buffer.
use super::{
    objects::{category, Frame},
    Result,
};
use egui::{Color32, ColorImage};
use render::{
    glam::{Vec2, Vec3},
    renderer::ObjectSurface,
};
use scene::{MapDocument, NodeId};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const PALETTE: &[(&str, [u8; 3])] = &[
    ("background", [16, 21, 30]),
    ("terrain", [86, 99, 108]),
    ("field", [228, 189, 84]),
    ("vegetation", [66, 164, 92]),
    ("building", [232, 103, 84]),
    ("road", [212, 219, 229]),
    ("bridge", [38, 231, 211]),
    ("water", [40, 122, 218]),
    ("rock", [144, 118, 101]),
    ("fence", [214, 122, 208]),
    ("gate", [255, 147, 55]),
    ("other", [127, 117, 166]),
];

fn semantic(label: &str) -> Color32 {
    let [r, g, b] = PALETTE.iter().find(|p| p.0 == label).unwrap_or(PALETTE.last().unwrap()).1;
    Color32::from_rgb(r, g, b)
}

fn instance_color(n: NodeId) -> Color32 {
    let v = n.index() as u32;
    let seed = v.wrapping_mul(2654435761);
    let hue = (seed >> 8) as f32 / 16777216.;
    egui::ecolor::Hsva::new(
        hue,
        0.64 + 0.32 * ((seed & 15) as f32 / 15.),
        0.62 + 0.38 * (((seed >> 4) & 15) as f32 / 15.),
        1.,
    )
    .into()
}

// Index field polygons in world X/Z. Large fields still get only one polygon copy.
#[derive(Default)]
struct Fields {
    polygons: Vec<Vec<Vec2>>,
    grid: HashMap<(i32, i32), Vec<usize>>,
    large: Vec<usize>,
}
fn cell(p: Vec2) -> (i32, i32) {
    ((p.x / 64.).floor() as i32, (p.y / 64.).floor() as i32)
}
impl Fields {
    fn new(map: &MapDocument) -> Self {
        let mut f = Fields::default();
        for field in map.field_set().fields {
            let poly = field.polygon_xz();
            let Some((lo, hi)) = scene::fields::geom::bounds(&poly) else {
                continue;
            };
            let ((a, b), (c, d)) = (cell(lo), cell(hi));
            let i = f.polygons.len();
            f.polygons.push(poly);
            if c.abs_diff(a) > 64 || d.abs_diff(b) > 64 {
                f.large.push(i);
                continue;
            }
            for x in a..=c {
                for z in b..=d {
                    f.grid.entry((x, z)).or_default().push(i);
                }
            }
        }
        f
    }
    fn contains(&self, p: Vec2) -> bool {
        self.grid
            .get(&cell(p))
            .into_iter()
            .flatten()
            .chain(&self.large)
            .any(|&i| scene::fields::geom::contains(&self.polygons[i], p))
    }
}

impl Frame {
    pub fn coverage(&self, map: &MapDocument, target: NodeId) -> usize {
        let nodes: HashSet<_> = map.subtree(target).iter().copied().collect();
        self.pixels
            .iter()
            .filter(|p| matches!(p.surface,ObjectSurface::Instance(i) if nodes.contains(&self.nodes[i as usize])))
            .count()
    }

    pub fn diagnostic(&self, map: &MapDocument, mode: &str, args: &Value, result: &mut Value) -> Result<ColorImage> {
        let [w, h] = self.view.size;
        let mut out = ColorImage::filled([w as usize, h as usize], Color32::BLACK);
        let c = self.view.camera;
        let proj = c.proj(w as f32 / h as f32);
        if mode == "depth" {
            let linear = |z: f32| (proj.w_axis.z - z * proj.w_axis.w) / (proj.z_axis.z - z * proj.z_axis.w);
            let mut max = 0.01f32;
            for p in &self.pixels {
                if p.surface != ObjectSurface::Background {
                    max = max.max(linear(p.depth));
                }
            }
            if let Some(v) = args.get("depthRange") {
                max = v.as_f64().ok_or("Expected depthRange in metres")? as f32;
                if !max.is_finite() || max <= 0. {
                    return Err("Expected positive depthRange".into());
                }
            }
            for (p, dst) in self.pixels.iter().zip(&mut out.pixels) {
                if p.surface != ObjectSurface::Background {
                    *dst = Color32::from_gray((255. - 254. * (linear(p.depth) / max).clamp(0., 1.)).round() as u8);
                }
            }
            result["depthRange"] = json!(max);
            return Ok(out);
        }
        let semantics = mode == "semantic";
        let fields = if semantics { Fields::new(map) } else { Fields::default() };
        if semantics {
            result["legend"] = json!(PALETTE.iter().copied().collect::<std::collections::BTreeMap<_, _>>());
            result["fields"] = json!(fields.polygons.len());
        }
        let inv = (proj * c.view()).inverse();
        let mut colors = HashMap::new();
        let bg = semantic("background");
        let foliage = semantic("vegetation");
        let ground = semantic("terrain");
        let field = semantic("field");
        for (i, (p, dst)) in self.pixels.iter().zip(&mut out.pixels).enumerate() {
            *dst = match p.surface {
                ObjectSurface::Background => bg,
                ObjectSurface::Terrain if semantics && !fields.polygons.is_empty() => {
                    let ndc = Vec3::new(
                        2. * ((i as u32 % w) as f32 + 0.5) / w as f32 - 1.,
                        1. - 2. * ((i as u32 / w) as f32 + 0.5) / h as f32,
                        p.depth,
                    );
                    let pos = inv.project_point3(ndc);
                    if fields.contains(Vec2::new(pos.x, pos.z)) {
                        field
                    } else {
                        ground
                    }
                }
                ObjectSurface::Terrain => ground,
                ObjectSurface::Foliage => foliage,
                ObjectSurface::Instance(slot) => {
                    let n = self.nodes[slot as usize];
                    *colors.entry(n).or_insert_with(|| {
                        if semantics {
                            semantic(category(map, n))
                        } else {
                            instance_color(n)
                        }
                    })
                }
            };
        }
        result["visibleNodes"] = json!(colors.len());
        Ok(out)
    }
}
