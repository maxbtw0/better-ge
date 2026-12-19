//! Resolve overlapping FS22 trailer changes before FS25 applies the options in
//! specialization order. Keep the independent cover selector and all functional
//! configuration indexes, prices, animations and nested tip-side changes.
use super::{BTreeMap, Document, Result};
use i3dxml::NodeId;

type State = BTreeMap<(String, String), String>;

#[derive(Default)]
struct Group {
    options: Vec<(NodeId, State)>,
    inactive: State,
    changes: Vec<NodeId>,
}

impl Group {
    fn read(x: &Document, tag: &str) -> Option<Self> {
        let mut group = Self::default();
        for option in x.iter_tag(tag) {
            let mut active = State::new();
            for n in x.children(option).filter(|&n| x.tag(n) == "objectChange") {
                let node = x.get(n, "node")?;
                for (attr, _) in x.attrs(n) {
                    if attr == "node" {
                        continue;
                    }
                    let (key, state) = if let Some(key) = attr.strip_suffix("Active") {
                        (key, &mut active)
                    } else {
                        (attr.strip_suffix("Inactive")?, &mut group.inactive)
                    };
                    if !matches!(
                        key,
                        "visibility" | "compoundChild" | "translation" | "rotation" | "scale"
                    ) {
                        return None;
                    }
                    let value = x.get(n, attr)?.into_owned();
                    if state
                        .insert((node.to_string(), key.into()), value.clone())
                        .is_some_and(|prev| prev != value)
                    {
                        return None;
                    }
                }
                group.changes.push(n);
            }
            group.options.push((option, active));
        }
        Some(group)
    }

    fn selected(&self, x: &Document, set: NodeId, name: &str) -> Option<&State> {
        let index = x
            .children(set)
            .find(|&n| x.tag(n) == "configuration" && x.get_raw(n, "name") == Some(name))?;
        let i = x
            .get_raw(index, "index")?
            .parse::<usize>()
            .ok()?
            .checked_sub(1)?;
        Some(&self.options.get(i)?.1)
    }
}

fn write_state(x: &mut Document, option: NodeId, state: State) -> Result<()> {
    let mut nodes = BTreeMap::new();
    for ((name, key), value) in state {
        let n = if let Some(&n) = nodes.get(&name) {
            n
        } else {
            let n = x.create_element_with("objectChange", &[("node", &name)]);
            x.append_child(option, n)?;
            nodes.insert(name, n);
            n
        };
        x.set(n, &format!("{key}Active"), &value);
    }
    Ok(())
}

pub(super) fn convert(x: &mut Document, scene: &Document, log: &mut Vec<String>) -> Result<()> {
    let root = x.root();
    let Some(sets) = x.find(root, "configurationSets") else {
        return Ok(());
    };
    if x.find(root, "designConfigurations").is_some() {
        return Ok(());
    }
    let (Some(types), Some(volume), Some(trailer), Some(cover)) = (
        Group::read(x, "vehicleTypeConfiguration"),
        Group::read(x, "fillVolumeConfiguration"),
        Group::read(x, "trailerConfiguration"),
        Group::read(x, "coverConfiguration"),
    ) else {
        return Ok(());
    };
    // Only migrate coupled sets where an inactive vehicle type overrides
    // both a freely selectable cover and a component of the selected body.
    if !types
        .inactive
        .keys()
        .any(|k| cover.inactive.contains_key(k))
        || !types
            .inactive
            .keys()
            .any(|k| volume.inactive.contains_key(k) || trailer.inactive.contains_key(k))
    {
        return Ok(());
    }
    let mut designs = vec![];
    for set in x.children(sets).filter(|&n| x.tag(n) == "configurationSet") {
        let (Some(kind), Some(body), Some(tip)) = (
            types.selected(x, set, "vehicleType"),
            volume.selected(x, set, "fillVolume"),
            trailer.selected(x, set, "trailer"),
        ) else {
            return Ok(());
        };
        if x.children(set)
            .any(|n| x.get_raw(n, "name") == Some("design"))
        {
            return Ok(());
        }
        let mut state = types.inactive.clone();
        state.extend(volume.inactive.clone());
        state.extend(trailer.inactive.clone());
        state.extend(body.clone());
        state.extend(tip.clone());
        state.extend(kind.clone());
        // A transport variant may pin the cover to "none". Only delegate
        // those changes when the pinned option produces exactly that state.
        for key in cover.inactive.keys() {
            if let Some(value) = kind.get(key) {
                let Some(pinned) = cover.selected(x, set, "cover") else {
                    return Ok(());
                };
                if pinned.get(key).or_else(|| cover.inactive.get(key)) != Some(value) {
                    return Ok(());
                }
            }
            state.remove(key);
        }
        designs.push((set, state));
    }
    if designs.is_empty() {
        return Ok(());
    }
    // Some original options only supply an active transform (e.g. the rear
    // hitch rotates for the auger). Restore the authored I3D transform when
    // switching back in the shop, even without reloading the scene.
    let keys = designs
        .iter()
        .flat_map(|(_, s)| s.keys().cloned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut map = None;
    for key in keys {
        if designs.iter().all(|(_, s)| s.contains_key(&key)) {
            continue;
        }
        let fallback = match key.1.as_str() {
            "rotation" | "translation" => "0 0 0",
            "scale" => "1 1 1",
            _ => return Ok(()),
        };
        let map = map.get_or_insert_with(|| {
            scene::MapDocument::from_document(scene.clone(), None, Default::default())
        });
        let id = super::super::placeable::resolve(x, map, &key.0)?;
        let value = map.document().get_raw(id, &key.1).unwrap_or(fallback);
        for (_, state) in &mut designs {
            state.entry(key.clone()).or_insert_with(|| value.to_owned());
        }
    }
    for group in [&types, &volume, &trailer, &cover] {
        for &n in &group.changes {
            x.remove(n)?;
        }
    }
    let group = x.create_element("designConfigurations");
    x.append_child(root, group)?;
    for (i, (set, state)) in designs.into_iter().enumerate() {
        let index = (i + 1).to_string();
        let link = x.create_element_with("configuration", &[("name", "design"), ("index", &index)]);
        x.append_child(set, link)?;
        let option = x.create_element("designConfiguration");
        for key in ["name", "params"] {
            if let Some(value) = x.get(set, key).map(|s| s.into_owned()) {
                x.set(option, key, &value);
            }
        }
        x.append_child(group, option)?;
        write_state(x, option, state)?;
    }
    for (option, active) in cover.options {
        let mut state = cover.inactive.clone();
        state.extend(active);
        write_state(x, option, state)?;
    }
    log.push(
        "Aufbau und Überladeeinrichtung je Konfigurationssatz festgelegt, Plane separat gesteuert."
            .into(),
    );
    Ok(())
}
