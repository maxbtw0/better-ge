//! Fahrzeugpositionen in der Vorschau. Die XML bleibt unverändert.
use super::Config;
use i3dxml::Document;
use render::glam::Vec3;
use scene::{MapDocument, NodeId, Transform};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub fold: f32,
    pub pipe: f32,
    pub yaw: f32,
}

impl Default for Pose {
    fn default() -> Self {
        Self { fold: 0., pipe: 0., yaw: -90. }
    }
}

#[derive(Default)]
pub struct Controls {
    pub fold: bool,
    pub pipe: bool,
    pub yaw: Option<(f32, f32)>,
}

fn number(doc: &Document, n: NodeId, key: &str) -> Option<f32> {
    doc.get_raw(n, key)?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn vector(doc: &Document, n: NodeId, key: &str, mut fallback: Vec3) -> Vec3 {
    if let Some(value) = doc.get_raw(n, key) {
        for (i, s) in value.split_whitespace().take(3).enumerate() {
            if let Ok(v) = s.parse::<f32>() {
                if v.is_finite() {
                    fallback[i] = v;
                }
            }
        }
    }
    fallback
}

fn limits(doc: &Document, node: NodeId) -> Option<(f32, f32)> {
    if doc.get_raw(node, "autoAimYRotation") != Some("true") {
        return None;
    }
    let lo = vector(doc, node, "minRotationLimits", Vec3::splat(-180.)).y;
    let hi = vector(doc, node, "maxRotationLimits", Vec3::splat(180.)).y;
    (lo < hi).then_some((lo, hi))
}

fn fold_reversed(doc: &Document, parts: NodeId) -> bool {
    if let Some(v) = number(doc, parts, "turnOnFoldDirection") {
        return v < 0.;
    }
    if number(doc, parts, "turnOnFoldMaxLimit").is_some_and(|v| v < 0.5) {
        return true;
    }
    if number(doc, parts, "turnOnFoldMinLimit").is_some_and(|v| v > 0.5) {
        return false;
    }
    number(doc, parts, "startMoveDirection") == Some(1.)
}

impl Config {
    pub fn controls(&self) -> Controls {
        let doc = &self.xml;
        let mut c = Controls::default();
        for n in doc.iter().filter(|&n| matches!(doc.tag(n), "foldingPart" | "pipeNode" | "animation") && self.active(n)) {
            match doc.tag(n) {
                "foldingPart" if doc.get_raw(n, "animationName").is_some() => c.fold = true,
                "pipeNode" => {
                    c.pipe = true;
                    c.yaw = c.yaw.or_else(|| limits(doc, n));
                }
                "animation" if is_pipe_animation(doc, n) => c.pipe = true,
                _ => {}
            }
        }
        c
    }

    /// `visibility`: Vorgaben der Konfiguration, sonst gilt die Sichtbarkeit der i3d.
    pub fn pose_scene(&self, map: &mut MapDocument, visibility: &HashMap<NodeId, bool>) {
        map.clear_preview();
        let doc = &self.xml;
        let mappings: HashMap<_, _> = doc.iter_tag("i3dMapping").filter_map(|n| Some((doc.get_raw(n, "id")?, doc.get_raw(n, "node")?))).collect();
        let lookup = |n| {
            let name = doc.get_raw(n, "node")?;
            map.node_by_index_path(mappings.get(name).copied().unwrap_or(name))
        };
        let mut poses = HashMap::new();
        let visible = |map: &MapDocument, n: NodeId| visibility.get(&n).copied().unwrap_or_else(|| map.own_visibility(n));
        let original = |n| (map.local_transform(n), visible(map, n));
        let mut clips = Vec::new();
        for n in doc.iter_tag("foldingPart").filter(|&n| self.active(n)) {
            if let (Some(name), Some(parts)) = (doc.get_raw(n, "animationName"), doc.parent(n)) {
                let reverse = fold_reversed(doc, parts) ^ (number(doc, n, "speedScale").unwrap_or(1.) < 0.);
                clips.push((name, if reverse { 1. - self.pose.fold } else { self.pose.fold }));
            }
        }
        for n in doc.iter_tag("animation").filter(|&n| is_pipe_animation(doc, n) && self.active(n)) {
            if let Some(name) = doc.get_raw(n, "name") {
                clips.push((name, if number(doc, n, "speedScale").unwrap_or(1.) < 0. { 1. - self.pose.pipe } else { self.pose.pipe }));
            }
        }
        for pipe in doc.iter_tag("pipeNode").filter(|&n| self.active(n)) {
            let Some(node) = lookup(pipe) else { continue };
            let states: Vec<_> = doc.children(pipe).filter(|&n| doc.tag(n) == "state").collect();
            if states.is_empty() {
                continue;
            }
            let last = doc
                .parent(pipe)
                .and_then(|n| doc.parent(n))
                .and_then(|p| doc.find(p, "states"))
                .and_then(|s| doc.get_raw(s, "unloading"))
                .and_then(|s| s.split_whitespace().last()?.parse::<usize>().ok())
                .unwrap_or(states.len())
                .clamp(1, states.len())
                - 1;
            let position = self.pose.pipe * last as f32;
            let i = position.floor() as usize;
            let (p, _) = poses.entry(node).or_insert_with(|| original(node));
            for (key, value) in [("rotation", &mut p.rotation_deg), ("translation", &mut p.translation)] {
                let a = vector(doc, states[i], key, *value);
                let b = vector(doc, states[(i + 1).min(last)], key, a);
                *value = a.lerp(b, position.fract());
            }
            if let Some((lo, hi)) = limits(doc, pipe) {
                let y = vector(doc, states[0], "rotation", p.rotation_deg).y;
                p.rotation_deg.y = y + (self.pose.yaw.clamp(lo, hi) - y) * self.pose.pipe;
            }
        }

        // Das Schwenken des Auswurfrohrs steuert auch die Gelenke der Schläuche.
        for tool in doc.iter_tag("movingTool").filter(|&n| self.active(n)) {
            let Some((pose, _)) = lookup(tool).and_then(|n| poses.get(&n)) else { continue };
            for dep in doc.children(tool).filter(|&n| doc.tag(n) == "dependentAnimation") {
                let (Some(name), Some(min), Some(max), Some(axis)) =
                    (doc.get_raw(dep, "name"), number(doc, dep, "minValue"), number(doc, dep, "maxValue"), number(doc, dep, "rotationAxis"))
                else {
                    continue;
                };
                if (1.0..=3.0).contains(&axis) && max != min {
                    clips.push((name, ((pose.rotation_deg[axis as usize - 1] - min) / (max - min)).clamp(0., 1.)));
                }
            }
        }
        for (name, t) in clips {
            let Some(anim) = doc.iter_tag("animation").find(|&n| doc.get_raw(n, "name") == Some(name) && doc.find(n, "part").is_some() && self.active(n))
            else {
                continue;
            };
            let mut parts: Vec<_> = doc.children(anim).filter(|&n| doc.tag(n) == "part" && doc.get_raw(n, "node").is_some()).collect();
            parts.sort_by(|&a, &b| number(doc, a, "startTime").unwrap_or(0.).total_cmp(&number(doc, b, "startTime").unwrap_or(0.)));
            let time = t * parts.iter().filter_map(|&n| number(doc, n, "endTime")).fold(0., f32::max);
            // Spätere Abschnitte übernehmen erst ab ihrem Start. In Pausen den letzten Wert halten.
            let mut written = std::collections::HashSet::new();
            for part in parts {
                let Some(node) = lookup(part) else { continue };
                let start = number(doc, part, "startTime").unwrap_or(0.);
                let end = number(doc, part, "endTime").unwrap_or(start);
                let u = if end > start {
                    ((time - start) / (end - start)).clamp(0., 1.)
                } else if time >= start {
                    1.
                } else {
                    0.
                };
                let (p, visible) = poses.entry(node).or_insert_with(|| original(node));
                for (a, b, value) in
                    [("startRot", "endRot", &mut p.rotation_deg), ("startTrans", "endTrans", &mut p.translation), ("startScale", "endScale", &mut p.scale)]
                {
                    if doc.get_raw(part, a).is_none() && doc.get_raw(part, b).is_none() {
                        continue;
                    }
                    if !written.insert((node, a)) && time < start {
                        continue;
                    }
                    let from = vector(doc, part, a, *value);
                    *value = from.lerp(vector(doc, part, b, from), u);
                }
                if let Some(v) = doc.get_raw(part, "visibility").filter(|_| time >= start) {
                    *visible = matches!(v, "true" | "1");
                }
            }
        }
        for &n in visibility.keys() {
            poses.entry(n).or_insert_with(|| original(n));
        }
        let changes: Vec<(NodeId, Transform, bool)> = poses.into_iter().map(|(n, (t, v))| (n, t, v)).collect();
        let mut moved = std::collections::HashSet::new();
        for &(node, transform, _) in &changes {
            if transform.matrix() != map.local_transform(node).matrix() {
                moved.extend(map.subtree(node).iter().copied());
            }
        }
        map.set_preview_pose(&changes);
        // Teleskopzylinder auf den bewegten Anschlusspunkt ausrichten. Lokale Z-Achse = Hubrichtung.
        for part in doc.iter_tag("movingPart").filter(|&n| self.active(n)) {
            let Some(punch) = doc.find(part, "translatingPart") else { continue };
            let get = |n, key| {
                let id = doc.get_raw(n, key)?;
                map.node_by_index_path(mappings.get(id).copied().unwrap_or(id))
            };
            let (Some(node), Some(tip), Some(target)) = (get(part, "node"), get(punch, "node"), get(part, "referencePoint")) else { continue };
            if (!moved.contains(&node) && !moved.contains(&target)) || map.parent(tip) != Some(node) {
                continue;
            }
            let mut cylinder = map.shown_transform(node);
            let mut rod = map.shown_transform(tip);
            if rod.translation.z.abs() < 1e-5 || rod.translation.truncate().length() > 0.01 {
                continue;
            }
            let Some(anchor) = map.world_matrix(target) else { continue };
            let parent = map.parent(node).and_then(|p| map.world_matrix(p)).unwrap_or_default();
            let delta = parent.inverse().transform_point3(anchor.w_axis.truncate()) - cylinder.translation;
            let Some(dir) = delta.try_normalize() else { continue };
            let Some(axis) = cylinder.matrix().z_axis.truncate().try_normalize() else { continue };
            let rot = render::glam::Quat::from_rotation_arc(axis, dir * rod.translation.z.signum());
            if cylinder.scale.z.abs() < 1e-6 {
                continue;
            }
            cylinder.rotation_deg = Transform::from_matrix(&(render::glam::Mat4::from_quat(rot) * cylinder.matrix())).rotation_deg;
            rod.translation.z = delta.length() / cylinder.scale.z.abs() * rod.translation.z.signum();
            map.set_preview_pose(&[(node, cylinder, visible(map, node)), (tip, rod, visible(map, tip))]);
        }
    }
}

fn is_pipe_animation(doc: &Document, n: NodeId) -> bool {
    doc.parent(n).is_some_and(|p| matches!(doc.tag(p), "pipe" | "pipeConfiguration"))
}

#[test]
#[ignore = "benötigt FS25"]
fn orbis_and_evion_fold_in_opposite_directions() {
    for (name, node, axis, closed) in [("orbis900", "0>0|5|0", 2, 150.), ("evion450", "0>0|9|6|2", 0, -135.)] {
        let path = scene::PathConfig::default().data_dir.join(format!("vehicles/claas/{name}/{name}.xml"));
        let mut c = Config::load(&path).unwrap();
        let mut map = MapDocument::open_with(&path.with_extension("i3d"), scene::OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
        let n = map.node_by_index_path(node).unwrap();
        assert!(c.controls().fold);
        c.pose_scene(&mut map, &HashMap::new());
        assert_eq!(map.shown_transform(n).rotation_deg[axis], closed, "{name}");
        c.pose.fold = 1.;
        c.pose.pipe = 1.;
        c.pose_scene(&mut map, &HashMap::new());
        assert_eq!(map.shown_transform(n).rotation_deg[axis], 0., "{name}");
        if name == "evion450" {
            let pipe = map.node_by_index_path("0>0|5|1|0").unwrap();
            assert_eq!(map.shown_transform(pipe).rotation_deg.y, -105.);
        }
    }
}
