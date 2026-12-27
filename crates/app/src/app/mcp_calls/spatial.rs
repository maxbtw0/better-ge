use super::*;
use crate::{
    camera::EditorCamera,
    panels::OpenMap,
    picking::{pick, Ray},
};
use scene::{
    glam::{Vec2, Vec3},
    NodeId,
};
use std::collections::HashMap;

pub const W: u32 = 1280;
pub const H: u32 = 720;

pub fn object(o: &OpenMap, n: NodeId) -> Value {
    json!({"node":n.index(),"stableId":o.map.stable_id(n),"name":o.map.name(n)})
}

pub fn target(o: &OpenMap, p: &Value) -> Result<NodeId, String> {
    if let Some(key) = p.get("stableId") {
        return key
            .as_str()
            .and_then(|s| o.map.resolve_id(s))
            .ok_or("Unknown or expired stableId".into());
    }
    p["node"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .map(|n| NodeId::from_index(n as usize))
        .filter(|&n| o.map.is_node(n))
        .ok_or("Expected a valid node or stableId".into())
}

pub fn vector<const N: usize>(p: &Value, key: &str) -> Result<[f32; N], String> {
    serde_json::from_value::<Vec<f32>>(p[key].clone())
        .ok()
        .and_then(|v| <[f32; N]>::try_from(v).ok())
        .filter(|v| v.iter().all(|x| x.is_finite()))
        .ok_or_else(|| format!("{key} needs {N} finite numbers"))
}

pub fn pixel(c: &EditorCamera, x: f32, y: f32) -> Ray {
    c.ray(
        Vec2::new(
            2. * (x + 0.5) / W as f32 - 1.,
            1. - 2. * (y + 0.5) / H as f32,
        ),
        W as f32 / H as f32,
    )
}

pub fn hit(o: &OpenMap, r: Ray, eye: Option<Vec3>) -> Option<(Option<NodeId>, f32)> {
    let mesh = pick(
        &o.map,
        &o.sync,
        Some(&o.refs),
        &r,
        eye.unwrap_or(r.origin),
        eye.is_some(),
    );
    let ground = o
        .terrain
        .as_deref()
        .and_then(|t| crate::field_overlay::ray_terrain(t, &r))
        .map(|p| p.distance(r.origin));
    if let Some(t) = ground.filter(|t| mesh.is_none_or(|(_, d)| *t < d)) {
        return Some((None, t));
    }
    mesh.map(|(n, d)| (Some(n), d))
}

// Sample actual pick rays so a building in front of another gets the label.
pub fn visible(o: &OpenMap, c: &EditorCamera) -> Vec<(NodeId, [u32; 2], usize)> {
    let mut groups = HashMap::<NodeId, Vec<[u32; 2]>>::new();
    for y in (20..H).step_by(40) {
        for x in (20..W).step_by(40) {
            if let Some((Some(n), _)) = hit(o, pixel(c, x as f32, y as f32), Some(c.position)) {
                groups.entry(n).or_default().push([x, y]);
            }
        }
    }
    let mut out = Vec::new();
    for (n, points) in groups {
        let mean = points
            .iter()
            .map(|&[x, y]| Vec2::new(x as f32, y as f32))
            .sum::<Vec2>()
            / points.len() as f32;
        let pos = points
            .iter()
            .min_by_key(|&&[x, y]| mean.distance_squared(Vec2::new(x as f32, y as f32)) as u32)
            .unwrap();
        out.push((n, *pos, points.len()));
    }
    out.sort_by_key(|(n, _, count)| (std::cmp::Reverse(*count), n.index()));
    out
}

#[derive(Clone, Copy)]
struct Bounds(Vec3, Vec3);
impl Bounds {
    fn intersects(self, b: Self) -> bool {
        self.0.cmple(b.1).all() && b.0.cmple(self.1).all()
    }
    fn distance(self, p: Vec3) -> f32 {
        p.distance(p.clamp(self.0, self.1))
    }
    fn union(self, b: Self) -> Self {
        Self(self.0.min(b.0), self.1.max(b.1))
    }
}

fn boxes(o: &OpenMap) -> HashMap<NodeId, Bounds> {
    let s = &o.sync;
    let mut cache = HashMap::new();
    let mut result = HashMap::<NodeId, Bounds>::new();
    for (i, inst) in s.instances.iter().enumerate() {
        let n = s.slot_node[i];
        if !inst.visible || inst.shadow_only || inst.invalid_attributes || !o.map.is_node(n) {
            continue;
        }
        let id = s.slot_shape[i];
        let key = (
            s.slot_ref[i],
            id,
            s.skinned_positions.contains_key(&n).then_some(n),
        );
        let Some((lo, hi)) = *cache.entry(key).or_insert_with(|| {
            let points = if let Some(file) = key.0 {
                &o.refs.pick_mesh(file, id)?.positions
            } else if let Some(v) = s.skinned_positions.get(&n) {
                v.as_ref()
            } else {
                &o.map.shape_entity(id)?.as_mesh()?.positions
            };
            scene::math::bounds3(points.iter().copied().map(Vec3::from_array))
        }) else {
            continue;
        };
        if let Some((a, b)) = scene::math::bounds3(
            scene::math::box_corners(lo, hi).map(|p| inst.model.transform_point3(p)),
        ) {
            let bounds = Bounds(a, b);
            result
                .entry(n)
                .and_modify(|v| *v = v.union(bounds))
                .or_insert(bounds);
        }
    }
    result
}

pub fn query(o: &mut OpenMap, c: &EditorCamera, p: &Value) -> Reply {
    let mode = p["mode"].as_str().unwrap_or("");
    let vec = |key| vector::<3>(p, key).map(Vec3::from_array);
    let limit = p["limit"].as_u64().unwrap_or(50).clamp(1, 500) as usize;
    match mode {
        "raycast" | "pixel" => {
            let r = if mode == "pixel" {
                let [x, y] = vector(p, "pixel")?;
                if !(0.0..W as f32).contains(&x) || !(0.0..H as f32).contains(&y) {
                    return Err("Pixel outside image".into());
                }
                pixel(c, x, y)
            } else {
                Ray {
                    origin: vec("origin")?,
                    dir: vec("direction")?
                        .try_normalize()
                        .ok_or("Invalid direction")?,
                }
            };
            let Some((n, d)) = hit(o, r, (mode == "pixel").then_some(c.position)) else {
                return Ok(Value::Null);
            };
            return Ok(
                json!({"object":n.map(|n|object(o,n)),"terrain":n.is_none(),"distance":d,"point":r.at(d).to_array()}),
            );
        }
        "visible" => {
            let hits = visible(o, c);
            return Ok(
                json!({"sampled":true,"total":hits.len(),"objects":hits.into_iter().take(limit).map(|(n,pos,_)|json!({"object":object(o,n),"pixel":pos})).collect::<Vec<_>>()}),
            );
        }
        "ground" => {
            let [x, z] = vector(p, "xz")?;
            o.map.load_heightmap().map_err(|e| e.to_string())?;
            let texture = o.map.texture_layer_at(x, z).and_then(|i| {
                o.map
                    .terrain_layers()?
                    .layers
                    .get(i)
                    .map(|l| l.name.clone())
            });
            let mut foliage = Vec::new();
            for d in o
                .map
                .plane_defs()
                .into_iter()
                .filter(|d| !d.foliage_types.is_empty())
            {
                let v = o
                    .map
                    .plane_value_at(d.file_id, x, z)
                    .map_err(|e| e.to_string())?
                    .unwrap_or(0);
                let bits = d.type_index_channels;
                let (index, state) = if bits > 0 {
                    (v & terrain::grid::bit_mask(bits), v >> bits)
                } else {
                    (u32::from(v != 0), v)
                };
                if let Some(name) = (index as usize)
                    .checked_sub(1)
                    .and_then(|i| d.foliage_types.get(i))
                {
                    foliage.push(json!({"name":name,"state":state}))
                }
            }
            return Ok(
                json!({"height":o.map.terrain_height_at(x,z),"slope":o.map.terrain_slope_at(x,z),"texture":texture,"foliage":foliage}),
            );
        }
        "box" | "nearest" | "radius" | "overlap" => {}
        _ => return Err("Unknown spatial mode".into()),
    }
    let bounds = boxes(o);
    let mut exclude = None;
    let area = match mode {
        "box" => {
            let b = Bounds(vec("min")?, vec("max")?);
            if !b.0.cmple(b.1).all() {
                return Err("min exceeds max".into());
            }
            Some(b)
        }
        "overlap" => {
            let n = target(o, p)?;
            let nodes = o.map.subtree(n);
            exclude = Some(nodes);
            Some(
                nodes
                    .iter()
                    .filter_map(|n| bounds.get(n).copied())
                    .reduce(Bounds::union)
                    .ok_or("No mesh bounds")?,
            )
        }
        _ => None,
    };
    let center = if let Some(b) = area {
        (b.0 + b.1) * 0.5
    } else {
        vec("center")?
    };
    let radius = if mode == "radius" {
        p["radius"]
            .as_f64()
            .filter(|&r| r >= 0.)
            .ok_or("Expected nonnegative radius")? as f32
    } else {
        f32::INFINITY
    };
    let name = p["name"].as_str().unwrap_or("").to_lowercase();
    let mut rows = Vec::new();
    for (n, b) in bounds {
        let d = b.distance(center);
        if d <= radius
            && area.is_none_or(|a| a.intersects(b))
            && exclude.is_none_or(|nodes| !nodes.contains(&n))
            && (name.is_empty() || o.map.name(n).to_lowercase().contains(&name))
        {
            rows.push((d, n, b));
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.index().cmp(&b.1.index())));
    if mode == "nearest" {
        rows.truncate(1)
    }
    Ok(
        json!({"total":rows.len(),"objects":rows.into_iter().take(limit).map(|(d,n,b)|json!({"object":object(o,n),"distance":d,"min":b.0.to_array(),"max":b.1.to_array()})).collect::<Vec<_>>()}),
    )
}

#[test]
fn bounds_and_center_ray() {
    let b = Bounds(Vec3::ZERO, Vec3::ONE);
    assert_eq!(b.distance(Vec3::new(4., 5., 1.)), 5.);
    assert!(b.intersects(Bounds(Vec3::ONE, Vec3::splat(2.))));
    assert!(!b.intersects(Bounds(Vec3::splat(2.), Vec3::splat(3.))));
    let c = EditorCamera::default();
    assert!(pixel(&c, 639.5, 359.5).dir.distance(c.forward()) < 1e-5);
}
