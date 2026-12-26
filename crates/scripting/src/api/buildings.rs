//! Lichter der Gebäude-XML (Placeable Toolkit).

use std::collections::HashMap;

use scene::placeable::lights::{self, LampModel, RealLightSettings, Switch, DEFAULT_LAMP};

use super::*;

/// Zugeordnete Gebäude-XML, sonst die zur i3d passende öffnen.
fn building(c: &mut Context<'_>) -> PyResult<()> {
    if c.map.placeable().is_some() {
        return Ok(());
    }
    let found = c.map.path().and_then(scene::placeable::find_placeable_xml);
    let (path, source) = found.ok_or_else(|| PyRuntimeError::new_err("No building XML assigned or found"))?;
    c.map.open_placeable(&path, source).map_err(err)
}

#[pyfunction(name = "getLights")]
fn get_lights(py: Python<'_>) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        building(c)?;
        let x = c.map.placeable().expect("zugeordnet");
        let l = lights::lights(x.doc());
        let node = |r: &str| x.node(c.map, r).map(|n| n.index());
        let value = serde_json::json!({
            "lamps": l.lamps.iter().map(|a| serde_json::json!({
                "node": a.link.as_deref().and_then(node), "filename": a.filename, "group": a.group, "color": a.color.map(|c| c.to_array()),
                "rotations": a.rotations.iter().map(|(n, r)| (n.clone(), r.to_array())).collect::<HashMap<_, _>>(),
            })).collect::<Vec<_>>(),
            "realLights": l.real.iter().map(|r| serde_json::json!({"node": node(&r.node), "group": r.group, "high": r.high})).collect::<Vec<_>>(),
            "shapes": l.shapes.iter().map(|s| serde_json::json!({"node": node(&s.node), "group": s.group})).collect::<Vec<_>>(),
            "groups": l.groups.iter().map(|g| serde_json::json!({
                "switch": switch_name(g.switch), "name": g.name, "trigger": g.trigger.as_deref().and_then(node), "times": g.times, "sound": g.sound,
            })).collect::<Vec<_>>(),
            "problems": lights::light_problems(c.map, x).iter().map(super::english).collect::<Vec<_>>(),
        });
        to_py(py, &value)
    })
}

fn switch_name(s: Switch) -> &'static str {
    match s {
        Switch::Trigger => "trigger",
        Switch::Time => "time",
        Switch::Night => "night",
    }
}

#[pyfunction(name = "addLightGroup")]
#[pyo3(signature = (switch="trigger", trigger=None))]
fn add_light_group(switch: &str, trigger: Option<usize>) -> PyResult<usize> {
    let kind = Switch::ALL.into_iter().find(|s| switch_name(*s) == switch).ok_or_else(|| PyValueError::new_err("switch: trigger, time or night"))?;
    ctx(|c| {
        building(c)?;
        let trigger = trigger.map(|n| node(c, n)).transpose()?;
        let r = c.map.edit_placeable(t!("Add light group"), |x, map| {
            let number = x.add_light_group()?;
            let el = lights::lights(x.doc()).groups[number - 1].el;
            x.set_light_switch(el, kind)?;
            if kind == Switch::Trigger {
                x.set_light_trigger(map, el, trigger)?;
            }
            Ok(number)
        });
        r.map_err(err)
    })
}

/// Gibt `(neu, geändert)` zurück.
#[pyfunction(name = "addLamps")]
#[pyo3(signature = (nodes, filename=None, group=1, color=None))]
fn add_lamps(nodes: OneOrMany, filename: Option<&str>, group: usize, color: Option<[f32; 3]>) -> PyResult<(usize, usize)> {
    ctx(|c| {
        building(c)?;
        let nodes = nodes.into_vec().into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        let r = c.map.edit_placeable(t!("Add lamps"), |x, map| {
            let added = x.add_lamps(map, &nodes, filename.unwrap_or(DEFAULT_LAMP), group)?;
            if color.is_some() {
                for l in lights::lights(x.doc()).lamps {
                    if l.link.as_deref().and_then(|r| x.node(map, r)).is_some_and(|n| nodes.contains(&n)) {
                        x.set_lamp_color(l.el, color.map(Into::into))?;
                    }
                }
            }
            Ok(added)
        });
        r.map_err(err)
    })
}

/// Gibt die Zahl der Lampen zurück.
#[pyfunction(name = "createRealLights")]
#[pyo3(signature = (group=1, settings=None))]
fn create_real_lights(group: usize, settings: Option<Bound<'_, PyAny>>) -> PyResult<usize> {
    let settings = merged(&RealLightSettings::default(), settings.as_ref())?;
    ctx(|c| {
        building(c)?;
        let (base, paths) = (c.map.placeable_base(), c.map.path_config().clone());
        let lamps = lights::lights(c.map.placeable().expect("zugeordnet").doc()).lamps;
        let mut models = HashMap::new();
        for l in lamps.iter().filter(|l| l.group == group) {
            if !models.contains_key(&l.filename) {
                models.insert(l.filename.clone(), LampModel::load(&l.filename, &base, &paths).map_err(err)?);
            }
        }
        let light = |l: &lights::Lamp| models.get(&l.filename).map(|m| m.pose(&l.rotations).light).unwrap_or_default();
        c.map.generate_real_lights(group, &settings, light).map(|r| r.lamps).map_err(err)
    })
}

functions!(get_lights, add_light_group, add_lamps, create_real_lights);
