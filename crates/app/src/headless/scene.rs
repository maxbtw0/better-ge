use std::collections::{BTreeMap, HashSet};

use ::scene::{Command, MapDocument, NodeId};
use serde::Deserialize;
use serde_json::{json, Value};

use super::Result;

pub fn summary(map: &MapDocument) -> Value {
    let mut types = BTreeMap::new();
    for &id in map.nodes() {
        *types.entry(map.tag(id)).or_insert(0usize) += 1;
    }
    json!({"nodes":map.node_count(),"types":types,"materials":map.materials().len(),
        "files":map.files().len(),"shapesFile":map.shapes_file_ref(),
        "modified":map.is_modified(),"canUndo":map.can_undo(),"canRedo":map.can_redo()})
}

fn node(map: &MapDocument, id: NodeId) -> Value {
    json!({"stableId":map.stable_id(id),"nodeId":map.node_id_attr(id),"name":map.name(id),"tag":map.tag(id),
        "parent":map.parent(id).map(|p|map.stable_id(p)),
        "worldPosition":map.world_matrix(id).map(|m|m.w_axis.truncate().to_array())})
}

pub(super) fn resolve(map: &MapDocument, key: &Value) -> Result<NodeId> {
    if let Some(key) = key.as_str() {
        return map.resolve_id(key).ok_or_else(|| "Unknown or expired stableId".into());
    }
    let id = key
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("Expected numeric nodeId or string stableId")?;
    let mut found = map.nodes().iter().copied().filter(|n| map.node_id_attr(*n) == Some(id));
    let n = found.next().ok_or_else(|| format!("No nodeId {id}"))?;
    if found.next().is_some() {
        return Err(format!("Ambiguous nodeId {id}, use stableId").into());
    }
    Ok(n)
}

pub fn detail(map: &MapDocument, key: &Value) -> Result<Value> {
    let id = resolve(map, key)?;
    let mut result = node(map, id);
    let t = map.local_transform(id);
    result["translation"] = json!(t.translation.to_array());
    result["rotation"] = json!(t.rotation_deg.to_array());
    result["scale"] = json!(t.scale.to_array());
    result["visible"] = json!(map.own_visibility(id));
    result["attributes"] = json!(map.attrs(id).into_iter().collect::<BTreeMap<_, _>>());
    result["children"] = json!(map.children_iter(id).count());
    Ok(result)
}

pub(super) fn page(items: impl Iterator<Item = Value>, args: &Value) -> Value {
    let limit = args["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let mut items: Vec<_> = items.skip(offset).take(limit + 1).collect();
    let next = (items.len() > limit).then(|| offset + limit);
    items.truncate(limit);
    json!({"items":items, "nextOffset":next})
}

pub fn search(map: &MapDocument, args: &Value) -> Result<Value> {
    let name = args["name"].as_str().unwrap_or("").to_lowercase();
    let tag = args["tag"].as_str();
    let parent = args.get("parent").map(|v| resolve(map, v)).transpose()?;
    let matches = map.nodes().iter().copied().filter(|&n| {
        parent.is_none_or(|p| map.parent(n) == Some(p))
            && tag.is_none_or(|s| map.tag(n).eq_ignore_ascii_case(s))
            && (name.is_empty() || map.name(n).to_lowercase().contains(&name))
    });
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
    let mut items = Vec::new();
    let mut total = 0;
    for n in matches {
        if total >= offset && items.len() < limit {
            items.push(node(map, n));
        }
        total += 1;
    }
    Ok(json!({"items":items,"total":total,"nextOffset": (total>offset.saturating_add(limit)).then(||offset+limit)}))
}

pub fn resources(map: &MapDocument, args: &Value) -> Value {
    let name = args["name"].as_str().unwrap_or("").to_lowercase();
    if args["kind"] == "files" {
        page(
            map.files()
                .iter()
                .filter(|f| f.filename.to_lowercase().contains(&name))
                .map(|f| json!({"fileId":f.file_id,"filename":f.filename})),
            args,
        )
    } else {
        page(
            map.materials()
                .iter()
                .filter(|m| m.name.to_lowercase().contains(&name))
                .map(|m| {
                    json!({"materialId":m.material_id,"name":m.name,"diffuse":m.diffuse_file,
                 "normal":m.normal_file,"gloss":m.gloss_file})
                }),
            args,
        )
    }
}

/// XML-only checks are identical for zipped and loose scenes, even without the base game.
pub fn check(map: &MapDocument, args: &Value) -> Value {
    let mut ids = HashSet::new();
    let mut findings = Vec::new();
    for &n in map.nodes() {
        let mut report = |issue: &str, value: String| {
            findings.push(
                json!({"issue":issue,"value":value,"stableId":map.stable_id(n),"nodeId":map.node_id_attr(n),"name":map.name(n)}),
            )
        };
        if let Some(id) = map.node_id_attr(n) {
            if !ids.insert(id) {
                report("duplicateNodeId", id.to_string());
            }
        }
        if let Some(s) = map.attr(n, "materialIds") {
            for id in i3dxml::id_list(&s) {
                if id.and_then(|i| map.material(i)).is_none() {
                    report("missingMaterial", id.map(|i| i.to_string()).unwrap_or_else(|| s.clone()));
                }
            }
        }
        if let Some(s) = map.attr(n, "fileId") {
            if s.trim().parse().ok().and_then(|i| map.file(i)).is_none() {
                report("missingFileId", s);
            }
        }
    }
    let count = findings.len();
    let mut out = page(findings.into_iter(), args);
    out["total"] = json!(count);
    out["checks"] = json!(["duplicateNodeId", "missingMaterial", "missingFileId"]);
    out
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Edit {
    node: Option<Value>,
    create_group: Option<String>,
    parent: Option<Value>,
    name: Option<String>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 3]>,
    scale: Option<[f32; 3]>,
    visible: Option<bool>,
    material: Option<MaterialEdit>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct MaterialEdit {
    slot: usize,
    material_id: u32,
}

fn valid_name(s: &str) -> Result<()> {
    if s.trim().is_empty() || s.chars().any(|c| c.is_control() || c == '\u{fffe}' || c == '\u{ffff}') {
        return Err("Invalid node name".into());
    }
    Ok(())
}

pub fn edit(map: &mut MapDocument, args: &Value) -> Result<Value> {
    let edits: Vec<Edit> = serde_json::from_value(args["edits"].clone())?;
    if !(1..=1000).contains(&edits.len()) {
        return Err("Expected 1 to 1000 edits".into());
    }
    let dry = args
        .get("dryRun")
        .map(|v| v.as_bool().ok_or("Invalid dryRun"))
        .transpose()?
        .unwrap_or(false);
    map.begin_transaction("Headless");
    let result = (|| -> Result<Value> {
        let mut changed = Vec::new();
        for e in edits {
            let id = match (e.node, e.create_group) {
                (Some(key), None) if e.parent.is_none() => {
                    if e.name.is_none()
                        && e.visible.is_none()
                        && e.translation.is_none()
                        && e.rotation.is_none()
                        && e.scale.is_none()
                        && e.material.is_none()
                    {
                        return Err("No node changes supplied".into());
                    }
                    resolve(map, &key)?
                }
                (None, Some(name)) if e.name.is_none() => {
                    valid_name(&name)?;
                    let parent = e.parent.as_ref().map(|p| resolve(map, p)).transpose()?;
                    map.execute(Command::CreateNode {
                        parent,
                        index: None,
                        tag: "TransformGroup".into(),
                        attrs: vec![("name".into(), name)],
                    })?
                    .created
                    .ok_or("Group creation failed")?
                }
                _ => return Err("Specify node or createGroup. parent only applies to createGroup".into()),
            };
            if let Some(name) = e.name {
                valid_name(&name)?;
                map.execute(Command::Rename { node: id, name })?;
            }
            if let Some(visible) = e.visible {
                map.execute(Command::SetVisibility { node: id, visible })?;
            }
            if let Some(m) = e.material {
                map.replace_subset_material(id, m.slot, m.material_id, false)?;
            }
            if e.translation.is_some() || e.rotation.is_some() || e.scale.is_some() {
                let mut transform = map.local_transform(id);
                if let Some(v) = e.translation {
                    transform.translation = v.into();
                }
                if let Some(v) = e.rotation {
                    transform.rotation_deg = v.into();
                }
                if let Some(v) = e.scale {
                    transform.scale = v.into();
                }
                if !transform.translation.is_finite() || !transform.rotation_deg.is_finite() || !transform.scale.is_finite() {
                    return Err("Non-finite transform".into());
                }
                map.execute(Command::SetTransform { node: id, transform })?;
            }
            changed.push(node(map, id));
        }
        // Check encoding before committing, e.g. a name outside the I3D character set.
        map.document().to_bytes()?;
        Ok(json!({"dryRun":dry,"count":changed.len(),"preview":&changed[..changed.len().min(50)]}))
    })();
    if dry || result.is_err() {
        map.cancel_transaction();
    } else {
        map.commit_transaction();
    }
    result
}
