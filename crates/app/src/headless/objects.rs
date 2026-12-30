//! A camera-local visibility map. Pixel ownership always refers to the original
//! node. Grouping and filtering only affect how the results are presented.
use super::{
    scene::{page, resolve},
    view::View,
    Result,
};
use crate::app::capture;
use render::{
    glam::Vec3,
    renderer::{ObjectPixel, ObjectSurface},
};
use scene::{MapDocument, NodeId};
use serde_json::{json, Value};
use std::collections::HashMap;

const COLORS: [[u8; 3]; 6] = [
    [0, 255, 221],
    [255, 166, 32],
    [245, 89, 202],
    [120, 170, 255],
    [192, 255, 55],
    [255, 94, 83],
];

pub struct Frame {
    pub view: View,
    pub(super) pixels: Vec<ObjectPixel>,
    pub(super) nodes: Vec<NodeId>,
}

pub(super) fn object(map: &MapDocument, n: NodeId) -> Value {
    json!({"stableId":map.stable_id(n),"nodeId":map.node_id_attr(n),"name":map.name(n),"tag":map.tag(n)})
}

pub(super) fn group(map: &MapDocument, n: NodeId) -> NodeId {
    std::iter::successors(Some(n), |&p| map.parent(p))
        .find(|&p| matches!(map.document().get_raw(p, "lockedgroup"), Some("true" | "1")))
        .unwrap_or(n)
}

const CATEGORIES: &[(&str, &[&str])] = &[
    ("bridge", &["bridge", "brücke", "bruecke"]),
    ("gate", &["gate", "hoftor"]),
    ("fence", &["fence", "zaun"]),
    ("road", &["road", "street", "highway", "strasse", "straße", "sidewalk"]),
    (
        "vegetation",
        &[
            "tree",
            "vegetation",
            "foliage",
            "/plants/",
            "bush",
            "oak",
            "pine",
            "birch",
            "elm",
            "maple",
            "hickory",
            "spruce",
        ],
    ),
    (
        "building",
        &[
            "building",
            "house",
            "barn",
            "garage",
            "shed",
            "hall",
            "factory",
            "silo",
            "warehouse",
            "placeable",
        ],
    ),
    ("water", &["water", "river", "lake", "pond", "ocean"]),
    ("rock", &["rock", "stone", "boulder"]),
    ("other", &[]),
];

pub(super) fn category(map: &MapDocument, n: NodeId) -> &'static str {
    // Prefer a concrete object name over its more general surroundings (e.g.
    // horizontalRockBigHalf under river). Only consult ancestors for generic LODs.
    let classify = |name: String| {
        let lower = name.to_lowercase();
        if lower.contains("signalbridge") || lower.contains("bridgeconnection") {
            return Some("other");
        }
        CATEGORIES
            .iter()
            .find(|(_, words)| words.iter().any(|w| lower.contains(w)))
            .map(|x| x.0)
    };
    classify(map.name(n))
        .or_else(|| {
            map.attr(n, "referenceId")
                .and_then(|id| map.file(id.parse().ok()?))
                .and_then(|file| classify(file.filename.clone()))
        })
        .or_else(|| {
            std::iter::successors(map.parent(n), |&p| map.parent(p))
                .take(5)
                .find_map(|p| classify(map.name(p)))
        })
        .unwrap_or("other")
}

struct Entry {
    node: NodeId,
    category: &'static str,
    count: u32,
    min: [u32; 2],
    max: [u32; 2],
    pixel: [u32; 2],
    distance: u32,
}
impl Entry {
    fn info(&self, map: &MapDocument) -> Value {
        json!({"object":object(map,self.node),"category":self.category,"pixels":self.count,
            "bounds":[self.min[0],self.min[1],self.max[0],self.max[1]],"pixel":self.pixel})
    }
}

struct Visible {
    entries: Vec<Entry>,
    // For outlining, keep the index of the group at each pixel. Zero is unselected.
    mask: Vec<u32>,
    targets: Vec<NodeId>,
    colors: Vec<usize>,
}

impl Frame {
    pub fn new(view: View, pixels: Vec<ObjectPixel>, slots: &[NodeId]) -> Self {
        Self {
            view,
            pixels,
            nodes: slots.to_vec(),
        }
    }

    pub fn pick(&self, map: &MapDocument, x: u32, y: u32) -> Value {
        let [w, h] = self.view.size;
        let p = self.pixels[(y * w + x) as usize];
        let (kind, node) = match p.surface {
            ObjectSurface::Background => return json!({"hit":null,"pixel":[x,y]}),
            ObjectSurface::Terrain => ("terrain", None),
            ObjectSurface::Foliage => ("foliage", None),
            ObjectSurface::Instance(i) => ("object", Some(self.nodes[i as usize])),
        };
        let ndc = Vec3::new(
            2. * (x as f32 + 0.5) / w as f32 - 1.,
            1. - 2. * (y as f32 + 0.5) / h as f32,
            p.depth,
        );
        let c = &self.view.camera;
        let world = (c.proj(w as f32 / h as f32) * c.view()).inverse().project_point3(ndc);
        json!({"pixel":[x,y],"hit":{"position":world.to_array(),"surface":kind,"terrain":kind=="terrain",
            "object":node.map(|n|object(map,n)),"group":node.map(|n|object(map,group(map,n))),
            "category":node.map(|n|category(map,n))}})
    }

    fn collect(&self, map: &MapDocument, args: &Value) -> Result<Visible> {
        let grouped = args["grouped"] != false;
        let filter = args["category"].as_str();
        if filter.is_some_and(|f| !CATEGORIES.iter().any(|(c, _)| *c == f)) {
            return Err("Unknown object category".into());
        }
        let name = args["name"].as_str().unwrap_or("").to_lowercase();
        let mut targets = Vec::new();
        if let Some(keys) = args.get("highlight").or_else(|| args.get("detail")) {
            let keys = keys
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(keys));
            if !(1..=COLORS.len()).contains(&keys.len()) {
                return Err("Expected one to six highlight targets".into());
            }
            for key in keys {
                let n = resolve(map, key)?;
                if targets.contains(&n) {
                    return Err("Duplicate highlight target".into());
                }
                targets.push(n);
            }
        }
        let mut colors = Vec::new();
        let [w, h] = self.view.size;
        let mut entries = Vec::<Entry>::new();
        let mut by_node = HashMap::<NodeId, u32>::new();
        let mut by_slot = vec![u32::MAX; self.nodes.len()];
        let mut mask = vec![0u32; self.pixels.len()];
        for (i, p) in self.pixels.iter().enumerate() {
            let ObjectSurface::Instance(s) = p.surface else { continue };
            let idx = &mut by_slot[s as usize];
            if *idx == u32::MAX {
                let n = self.nodes[s as usize];
                *idx = 0;
                let (key, color) = if targets.is_empty() {
                    (if grouped { group(map, n) } else { n }, 0)
                } else {
                    // Nested selections give precedence to the most specific target.
                    let Some(i) =
                        std::iter::successors(Some(n), |&p| map.parent(p)).find_map(|p| targets.iter().position(|&id| p == id))
                    else {
                        continue;
                    };
                    (targets[i], i)
                };
                let cat = category(map, n);
                if filter.is_some_and(|f| f != cat)
                    || (!name.is_empty()
                        && !map.name(n).to_lowercase().contains(&name)
                        && !map.name(key).to_lowercase().contains(&name))
                {
                    continue;
                }
                *idx = *by_node.entry(key).or_insert_with(|| {
                    colors.push(color);
                    entries.push(Entry {
                        node: key,
                        category: cat,
                        count: 0,
                        min: [w, h],
                        max: [0, 0],
                        pixel: [0, 0],
                        distance: u32::MAX,
                    });
                    entries.len() as u32
                });
            }
            if *idx == 0 {
                continue;
            }
            mask[i] = *idx;
            let e = &mut entries[*idx as usize - 1];
            let (x, y) = (i as u32 % w, i as u32 / w);
            e.count += 1;
            e.min = [e.min[0].min(x), e.min[1].min(y)];
            e.max = [e.max[0].max(x), e.max[1].max(y)];
        }
        // A rectangle centre may be sky, a window or another object. Always
        // return an actual covered pixel closest to that centre.
        for (i, &id) in mask.iter().enumerate() {
            if id == 0 {
                continue;
            }
            let e = &mut entries[id as usize - 1];
            let (x, y) = (i as u32 % w, i as u32 / w);
            let d = (2 * x).abs_diff(e.min[0] + e.max[0]).pow(2) + (2 * y).abs_diff(e.min[1] + e.max[1]).pow(2);
            if d < e.distance {
                e.pixel = [x, y];
                e.distance = d;
            }
        }
        entries.sort_by_key(|e| (std::cmp::Reverse(e.count), e.node.index()));
        Ok(Visible {
            entries,
            mask,
            targets,
            colors,
        })
    }

    pub fn list(&self, map: &MapDocument, args: &Value) -> Result<Value> {
        let data = self.collect(map, args)?;
        let mut result = page(data.entries.iter().map(|e| e.info(map)), args);
        result["total"] = json!(data.entries.len());
        result["size"] = json!(self.view.size);
        Ok(result)
    }

    pub fn annotate(&self, map: &MapDocument, args: &Value, image: &mut egui::ColorImage, result: &mut Value) -> Result<()> {
        let data = self.collect(map, args)?;
        let mut labels = Vec::new();
        if ["highlight", "category", "detail"].iter().any(|k| args.get(k).is_some()) {
            let w = image.size[0];
            if !data.targets.is_empty() {
                result["highlights"]=json!(data.targets.iter().enumerate().map(|(i,&n)|{
                    json!({"object":object(map,n),"rgb":COLORS[i],"pixels":data.entries.iter().find(|e|e.node==n).map_or(0,|e|e.count)})
                }).collect::<Vec<_>>());
            }
            for (i, &id) in data.mask.iter().enumerate() {
                if id == 0 {
                    continue;
                }
                let [r, g, b] = COLORS[data.colors[id as usize - 1]];
                let color = egui::Color32::from_rgb(r, g, b);
                let x = i % w;
                let edge = x == 0
                    || x + 1 == w
                    || i < w
                    || i + w >= data.mask.len()
                    || [i - 1, i + 1, i - w, i + w].iter().any(|&j| data.mask[j] != id);
                image.pixels[i] = if edge {
                    color
                } else {
                    image.pixels[i].lerp_to_gamma(color, 0.22)
                };
            }
        }
        let limit = args["labelLimit"].as_u64().unwrap_or(16).min(200) as usize;
        if args["ids"] == true {
            let mut used = Vec::new();
            for entry in &data.entries {
                if labels.len() >= limit {
                    break;
                }
                let id = labels.len() + 1;
                if capture::label(image, entry.pixel, id, &mut used) {
                    let mut info = entry.info(map);
                    info["label"] = json!(id);
                    labels.push(info);
                }
            }
        }
        result["matchedObjects"] = json!(data.entries.len());
        result["labels"] = json!(labels);
        Ok(())
    }
}
