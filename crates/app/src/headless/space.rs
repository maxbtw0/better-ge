//! Spatial metadata comes from the full document even when the GPU holds only a region.
use super::{
    objects::{category, group, object},
    scene::{page, resolve},
    Result,
};
use render::glam::{Vec2, Vec3, Vec4};
use scene::{MapDocument, NodeId};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize)]
pub struct Region(pub [f32; 3]);

impl Region {
    pub fn parse(value: &Value) -> Result<Option<Self>> {
        if value.is_null() {
            return Ok(None);
        }
        let v: [f32; 3] = serde_json::from_value(value.clone())?;
        if !v.iter().all(|n| n.is_finite()) || !(0.1..=100000.).contains(&v[2]) {
            return Err("Expected region [world X, world Z, radius in metres]".into());
        }
        Ok(Some(Self(v)))
    }
    fn overlaps(self, b: Vec4) -> bool {
        let [x, z, r] = self.0;
        Vec2::new(x, z).distance(Vec2::new(b.x, b.z)) <= r + b.w
    }
}

pub struct Selection {
    pub nodes: HashSet<NodeId>,
    pub shapes: BTreeSet<u32>,
    pub materials: HashSet<u32>,
}

impl Selection {
    pub fn new(map: &MapDocument, region: Region) -> Self {
        let mut out = Self {
            nodes: HashSet::new(),
            shapes: BTreeSet::new(),
            materials: HashSet::new(),
        };
        let mut bounds = HashMap::new();
        for &n in map.nodes() {
            if let Some(inst) = map.render_instance(n) {
                let local = *bounds.entry(inst.shape_id).or_insert_with(|| {
                    map.shape_entity(inst.shape_id)
                        .and_then(|e| e.as_mesh())
                        .filter(|m| !m.positions.is_empty())
                        .map_or(Vec4::ZERO, |m| {
                            m.bounding_sphere
                                .map(Vec4::from)
                                .filter(|s| s.is_finite() && s.w > 0.)
                                .unwrap_or_else(|| render::geometry::bounding_sphere(&m.positions))
                        })
                });
                let b = render::world_sphere(&inst.world, local);
                if region.overlaps(b) {
                    out.nodes.insert(n);
                    out.shapes.insert(inst.shape_id);
                    out.materials.extend(inst.material_ids);
                }
            } else if map.tag(n) == "ReferenceNode"
                && map.world_matrix(n).is_some_and(|m| {
                    // Map-wide references such as water planes use world-space vertices
                    // and an origin pivot. Their bounds are unknown before loading.
                    let p = m.w_axis.truncate();
                    p.x.hypot(p.z) < 0.01 || region.overlaps(p.extend(0.))
                })
            {
                out.nodes.insert(n);
            }
        }
        out
    }
}

fn position(map: &MapDocument, n: NodeId) -> Vec3 {
    map.world_matrix(n).map_or(Vec3::ZERO, |m| m.w_axis.truncate())
}

pub fn query(map: &MapDocument, args: &Value, relations: bool) -> Result<Value> {
    let source = args.get("node").map(|v| resolve(map, v)).transpose()?;
    let center = match (source, args.get("center")) {
        (Some(n), None) => position(map, n),
        (None, Some(_)) if !relations => Vec3::from(crate::app::spatial::vector::<3>(args, "center")?),
        _ => return Err("Specify a node or (for nearby) one world center".into()),
    };
    let radius = args
        .get("radius")
        .map(|r| r.as_f64().ok_or("Expected numeric radius"))
        .transpose()?
        .unwrap_or(100.) as f32;
    if !(0.0..=100000.).contains(&radius) {
        return Err("Radius must be in 0..100000 metres".into());
    }
    let mut ancestors = Vec::new();
    if let Some(n) = source {
        ancestors.extend(std::iter::successors(map.parent(n), |&p| map.parent(p)));
    }
    let container = source.map(|n| group(map, n));
    let name = args["name"].as_str().unwrap_or("").to_lowercase();
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for &n in map.nodes() {
        if !matches!(map.tag(n), "ReferenceNode" | "Shape" | "Spline") {
            continue;
        }
        let key = if args["grouped"] == false { n } else { group(map, n) };
        if source == Some(n) || source == Some(key) || seen.contains(&key) {
            continue;
        }
        let point = position(map, key);
        let delta = point - center;
        let dist = Vec2::new(delta.x, delta.z).length();
        if !dist.is_finite() || dist > radius {
            continue;
        }
        if !name.is_empty() && !map.name(n).to_lowercase().contains(&name) && !map.name(key).to_lowercase().contains(&name) {
            continue;
        }
        let cat = category(map, n);
        if args["category"].as_str().is_some_and(|c| cat != c) {
            continue;
        }
        seen.insert(key);
        hits.push((dist, key, point, cat));
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.index().cmp(&b.1.index())));
    let mut result = page(
        hits.iter().map(|&(distance, n, point, cat)| {
            let mut item = json!({"object":object(map,n),"worldPosition":point.to_array(),"distance":distance,"category":cat,
        "offsetXYZ":(point-center).to_array()});
            if relations {
                let common = std::iter::successors(Some(n), |&p| map.parent(p)).find(|p| ancestors.contains(p));
                item["commonAncestor"] = json!(common.map(|p| object(map, p)));
                item["relation"] = json!(if source
                    .is_some_and(|src| std::iter::successors(map.parent(n), |&p| map.parent(p)).any(|p| p == src))
                {
                    "descendant"
                } else if container == Some(group(map, n)) {
                    "sameLockedGroup"
                } else if map.parent(n).is_some() && map.parent(n) == source.and_then(|s| map.parent(s)) {
                    "sibling"
                } else {
                    "nearby"
                });
            }
            item
        }),
        args,
    );
    result["total"] = json!(hits.len());
    result["center"] = json!(center.to_array());
    result["radius"] = json!(radius);
    if relations {
        result["ancestors"] = json!(ancestors.iter().map(|&n| object(map, n)).collect::<Vec<_>>());
        result["group"] = json!(container.map(|n| object(map, n)));
        result["fields"] = json!(map
            .field_set()
            .fields
            .into_iter()
            .filter(|f| scene::fields::geom::contains(&f.polygon_xz(), Vec2::new(center.x, center.z)))
            .map(|f| object(map, f.node))
            .collect::<Vec<_>>());
    }
    Ok(result)
}
