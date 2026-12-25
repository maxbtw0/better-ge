//! Prozedurale Platzierung: Zusammenstellungen frei verteilen, Masken und Regeln wie im GE.

use scene::brush::{hash01, Brush, BrushShape, RasterMap};
use scene::glam::Vec2;
use scene::procedural::{basegame_trees, Area, Capsule, Item, Kind, PlaceOptions, PlaceStats, Preset, Rule, RuleScript, Source, MASK_FULL};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::terrain::ground_points;
use super::*;
use std::cell::RefCell;

/// Eintrag eines Presets im dict-Format der API.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    foliage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    texture: Option<String>,
    percent: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scale: Option<(f32, f32)>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PerKind {
    trees: Option<f32>,
    foliage: Option<f32>,
    textures: Option<f32>,
}

impl PerKind {
    fn of(v: [f32; 3]) -> Self {
        Self { trees: Some(v[0]), foliage: Some(v[1]), textures: Some(v[2]) }
    }

    fn apply(&self, to: &mut [f32; 3], max: f32) -> PyResult<()> {
        for (t, v) in to.iter_mut().zip([self.trees, self.foliage, self.textures]) {
            let v = v.unwrap_or(*t);
            if !(0.0..=max).contains(&v) {
                return Err(PyValueError::new_err(format!("density und patch liegen zwischen 0 und {max}")));
            }
            *t = v;
        }
        Ok(())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PresetDict {
    name: String,
    items: Vec<Entry>,
    density: PerKind,
    patch: PerKind,
    slope: Option<(f32, f32)>,
    seed: Option<u32>,
}

/// Preset aus einem dict oder nur der Liste seiner Einträge.
fn preset(v: &Bound<'_, PyAny>) -> PyResult<Preset> {
    let value = match from_py(v)? {
        serde_json::Value::Array(items) => json!({ "items": items }),
        v => v,
    };
    let d: PresetDict = serde_json::from_value(value).map_err(|e| PyValueError::new_err(format!("Preset: {e}")))?;
    let mut p = Preset { name: d.name, ..Default::default() };
    for e in d.items {
        let source = match (e.file, e.foliage, e.texture) {
            (Some(file), None, None) => Source::Tree { file: file.replace('\\', "/") },
            (None, Some(name), None) => Source::Foliage { name, state: e.state.unwrap_or(1) },
            (None, None, Some(name)) => Source::Texture { name },
            _ => return Err(PyValueError::new_err("Jeder Eintrag braucht genau eines von file, foliage oder texture")),
        };
        let mut i = Item::new(source);
        i.percent = e.percent.unwrap_or(100.0);
        i.spacing = e.spacing.unwrap_or(i.spacing);
        (i.scale_min, i.scale_max) = e.scale.unwrap_or((1.0, 1.0));
        let tree = i.source.kind() == Kind::Tree;
        if !(i.percent >= 0.0) || tree && !(i.spacing > 0.0 && i.scale_min > 0.0 && i.scale_max >= i.scale_min) {
            return Err(PyValueError::new_err("percent ab 0, spacing über 0, scale = (von, bis) über 0"));
        }
        if p.items.iter().any(|x| x.source == i.source) {
            return Err(PyValueError::new_err(format!("Eintrag doppelt: {:?}", i.source)));
        }
        p.items.push(i);
    }
    if p.items.is_empty() {
        return Err(PyValueError::new_err("Das Preset hat keine Einträge"));
    }
    Kind::ALL.into_iter().for_each(|k| p.normalize(k));
    d.density.apply(&mut p.density, 100.0)?;
    d.patch.apply(&mut p.patch, 1000.0)?;
    p.slope = d.slope.unwrap_or(p.slope);
    p.seed = d.seed.unwrap_or(p.seed);
    Ok(p)
}

fn preset_dict(p: &Preset) -> PresetDict {
    let entry = |i: &Item| {
        let mut e = Entry { file: None, foliage: None, state: None, texture: None, percent: Some(i.percent), spacing: None, scale: None };
        match &i.source {
            Source::Tree { file } => {
                e.file = Some(file.clone());
                e.spacing = Some(i.spacing);
                e.scale = Some((i.scale_min, i.scale_max));
            }
            Source::Foliage { name, state } => (e.foliage, e.state) = (Some(name.clone()), Some(*state)),
            Source::Texture { name } => e.texture = Some(name.clone()),
            Source::Other { .. } => return None,
        }
        Some(e)
    };
    PresetDict {
        name: p.name.clone(),
        items: p.items.iter().filter_map(entry).collect(),
        density: PerKind::of(p.density),
        patch: PerKind::of(p.patch),
        slope: Some(p.slope),
        seed: Some(p.seed),
    }
}

thread_local!(static RULE: RefCell<Vec<(Rule, PlaceOptions)>> = const { RefCell::new(Vec::new()) });

/// Macht `rule` für die Dauer von `f` über `getPlacementRule` sichtbar.
pub(crate) fn with_rule<R>(rule: &Rule, options: &PlaceOptions, f: impl FnOnce() -> R) -> R {
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            RULE.with_borrow_mut(|r| r.pop());
        }
    }
    RULE.with_borrow_mut(|r| r.push((rule.clone(), options.clone())));
    let _pop = Pop;
    f()
}

fn mask_id(c: &Context<'_>, name: &str) -> PyResult<u32> {
    let mask = c.map.placement_masks().into_iter().find(|m| m.name.eq_ignore_ascii_case(name));
    mask.map(|m| m.file_id).ok_or_else(|| PyValueError::new_err(format!("Maske {name} nicht gefunden")))
}

fn mask_at(c: &Context<'_>, id: u32, p: Vec2) -> f32 {
    let (Some(geo), Some(img)) = (c.map.terrain_geo(), c.map.plane(id)) else { return 0.0 };
    RasterMap::texels(geo, img.width(), img.height()).texel(p).map_or(0.0, |(x, y)| img.get(x, y) as f32 / MASK_FULL as f32)
}

fn options(target: Option<String>, fields: bool, replace: bool) -> PlaceOptions {
    let d = PlaceOptions::default();
    PlaceOptions { target: target.unwrap_or(d.target), skip_fields: !fields, replace_foliage: replace, ..d }
}

/// Lädt, was die Platzierung liest.
fn prepare<'a>(c: &mut Context<'_>, presets: impl IntoIterator<Item = &'a Preset>) -> PyResult<()> {
    c.map.load_heightmap().map_err(err)?;
    let textures = presets.into_iter().any(|p| p.has(Kind::Texture));
    if textures && c.map.terrain_weights().is_none() {
        return Err(PyRuntimeError::new_err("Textur-Weights noch nicht geladen"));
    }
    Ok(())
}

fn stats(py: Python<'_>, s: &PlaceStats) -> PyResult<Py<PyAny>> {
    to_py(py, &json!({ "trees": s.trees, "removedTrees": s.removed_trees, "foliage": s.foliage, "textures": s.textures, "skipped": s.skipped }))
}

/// Pinselzüge durch die Punkte.
fn strokes(points: Vec<Vec<f32>>, radius: f32, hardness: f32, connect: bool) -> PyResult<Vec<Capsule>> {
    if !(radius.is_finite() && radius > 0.0) || !(0.0..=1.0).contains(&hardness) {
        return Err(PyValueError::new_err("radius über 0, hardness zwischen 0 und 1"));
    }
    let p = ground_points(points)?;
    let capsule = |from: Vec2, to: Vec2| Capsule { brush: Brush { center: from, radius, hardness, opacity: 1.0, shape: BrushShape::Round }, from, to };
    Ok(if connect && p.len() > 1 { p.windows(2).map(|w| capsule(w[0], w[1])).collect() } else { p.into_iter().map(|q| capsule(q, q)).collect() })
}

/// Preset an den Punkten verteilen, ganz ohne Maske.
#[pyfunction(name = "placeProcedural")]
#[pyo3(signature = (preset, points, radius, *, hardness=1.0, connect=false, target=None, fields=false, replaceFoliage=true, remove=false))]
#[allow(clippy::too_many_arguments)]
fn place_procedural(
    py: Python<'_>, preset: Bound<'_, PyAny>, points: Vec<Vec<f32>>, radius: f32, hardness: f32, connect: bool, target: Option<String>, fields: bool,
    replaceFoliage: bool, remove: bool,
) -> PyResult<Py<PyAny>> {
    let preset = self::preset(&preset)?;
    let strokes = strokes(points, radius, hardness, connect)?;
    let o = options(target, fields, replaceFoliage);
    ctx(|c| {
        prepare(c, [&preset])?;
        let mut trees = c.map.tree_index(&o, &[&preset]);
        let label = if remove { "Platzierung entfernen" } else { "Prozedurale Platzierung" };
        let result = c.map.with_stroke(label, |m| {
            let mut sum = PlaceStats::default();
            for s in &strokes {
                let (min, max) = s.bounds();
                let weight = |p: Vec2| s.weight(p);
                let area = Area { min, max, weight: &weight };
                sum.add(if remove { m.clear_placed(&[&preset], &area, &o, &mut trees)? } else { m.place_preset(&preset, &area, &o, &mut trees)? });
            }
            Ok(sum)
        });
        stats(py, &result.map_err(err)?)
    })
}

/// Bäume des Basegames als dicts mit `file`, `label` und `species`.
#[pyfunction(name = "getPlacementTrees")]
fn get_placement_trees(py: Python<'_>) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let list: Vec<_> = basegame_trees(c.map.path_config()).into_iter().map(|t| json!({ "file": t.file, "label": t.label, "species": t.species })).collect();
        to_py(py, &list)
    })
}

/// Namen der Masken.
#[pyfunction(name = "getPlacementMasks")]
fn get_placement_masks() -> PyResult<Vec<String>> {
    ctx(|c| Ok(c.map.placement_masks().into_iter().map(|m| m.name).collect()))
}

/// Legt eine leere Maske an.
#[pyfunction(name = "createPlacementMask")]
fn create_placement_mask(name: &str) -> PyResult<()> {
    ctx(|c| c.map.add_placement_mask(name).map(|_| ()).map_err(err))
}

/// Nimmt eine Maske samt ihren Regeln aus der Map.
#[pyfunction(name = "deletePlacementMask")]
fn delete_placement_mask(name: &str) -> PyResult<()> {
    ctx(|c| c.map.remove_placement_mask(name).map(|_| ()).map_err(err))
}

/// Malt in eine Maske; gibt die geänderten Texel zurück.
#[pyfunction(name = "paintPlacementMask")]
#[pyo3(signature = (name, points, radius, *, remove=false, hardness=1.0, connect=false))]
fn paint_placement_mask(name: &str, points: Vec<Vec<f32>>, radius: f32, remove: bool, hardness: f32, connect: bool) -> PyResult<usize> {
    let strokes = strokes(points, radius, hardness, connect)?;
    ctx(|c| {
        let id = mask_id(c, name)?;
        let value = if remove { 0 } else { MASK_FULL };
        let paint = |m: &mut scene::MapDocument| {
            strokes.iter().try_fold(0, |n, s| {
                let (min, max) = s.bounds();
                let weight = |p: Vec2| s.weight(p);
                Ok(n + m.paint_placement_mask(id, &Area { min, max, weight: &weight }, MASK_FULL, value)?)
            })
        };
        c.map.with_stroke("Maske malen", paint).map_err(err)
    })
}

/// Regeln in Ausführungsreihenfolge.
#[pyfunction(name = "getPlacementRules")]
fn get_placement_rules(py: Python<'_>) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let script = |r: &Rule| match &r.script {
            RuleScript::Scatter => "scatter".to_string(),
            RuleScript::ClearFoliage => "clearFoliage".into(),
            RuleScript::ClearAll => "clearAll".into(),
            RuleScript::GeOnly(s) => s.clone(),
        };
        let rule = |r: &Rule| json!({ "mask": r.mask, "enabled": r.enabled, "script": script(r), "editable": r.editable(), "python": r.python, "preset": preset_dict(&r.preset) });
        to_py(py, &c.map.placement_rules().iter().map(rule).collect::<Vec<_>>())
    })
}

fn rule_index(c: &Context<'_>, index: usize) -> PyResult<Rule> {
    c.map.placement_rules().into_iter().nth(index).ok_or_else(|| PyValueError::new_err(format!("Regel {index} gibt es nicht")))
}

/// Legt eine Regel an und gibt ihre Nummer zurück.
#[pyfunction(name = "createPlacementRule")]
#[pyo3(signature = (mask, preset=None, *, python=None))]
fn create_placement_rule(mask: &str, preset: Option<Bound<'_, PyAny>>, python: Option<String>) -> PyResult<usize> {
    let preset = match (preset, &python) {
        (Some(p), _) => self::preset(&p)?,
        (None, Some(file)) => {
            let stem = std::path::Path::new(file).file_stem().unwrap_or_default().to_string_lossy();
            Preset { name: stem.into_owned(), ..Default::default() }
        }
        (None, None) => return Err(PyValueError::new_err("preset oder python angeben")),
    };
    ctx(|c| {
        let found = c.map.placement_masks().into_iter().find(|m| m.name.eq_ignore_ascii_case(mask));
        let mask = found.ok_or_else(|| PyValueError::new_err(format!("Maske {mask} nicht gefunden")))?.name;
        c.map.set_placement_rule(None, &Rule { python, ..Rule::new(&mask, preset) }).map_err(err)
    })
}

/// Ändert `mask`, `preset` oder `enabled` einer Regel.
#[pyfunction(name = "setPlacementRule")]
#[pyo3(signature = (index, *, mask=None, preset=None, enabled=None, python=None))]
fn set_placement_rule(index: usize, mask: Option<String>, preset: Option<Bound<'_, PyAny>>, enabled: Option<bool>, python: Option<String>) -> PyResult<()> {
    let preset = preset.as_ref().map(self::preset).transpose()?;
    ctx(|c| {
        let mut r = rule_index(c, index)?;
        if mask.is_none() && preset.is_none() && python.is_none() {
            return enabled.map_or(Ok(()), |on| c.map.enable_placement_rule(index, on).map_err(err));
        }
        if !r.editable() {
            return Err(PyValueError::new_err("Diese Regel lässt sich nur im GIANTS Editor ändern"));
        }
        r.mask = mask.unwrap_or(r.mask);
        r.preset = preset.unwrap_or(r.preset);
        r.enabled = enabled.unwrap_or(r.enabled);
        r.python = python.or(r.python).filter(|p| !p.is_empty());
        c.map.set_placement_rule(Some(index), &r).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "deletePlacementRule")]
fn delete_placement_rule(index: usize) -> PyResult<()> {
    ctx(|c| {
        rule_index(c, index)?;
        c.map.remove_placement_rule(index).map_err(err)
    })
}

/// Führt alle eingeschalteten Regeln aus.
#[pyfunction(name = "runPlacementRules")]
#[pyo3(signature = (*, clear=true, target=None, fields=false))]
fn run_placement_rules(py: Python<'_>, clear: bool, target: Option<String>, fields: bool) -> PyResult<Py<PyAny>> {
    let o = options(target, fields, false);
    ctx(|c| {
        let rules = c.map.placement_rules();
        let presets: Vec<&Preset> = rules.iter().map(|r| &r.preset).collect();
        prepare(c, presets.iter().copied())?;
        let mut trees = c.map.tree_index(&o, &presets);
        let terrain_height = c.terrain_height;
        let mut python = |map: &mut scene::MapDocument, r: &Rule, o: &PlaceOptions| {
            crate::run_placement_rule(Context { map, terrain_height }, r, o).map(|_| ()).map_err(|e| e.message)
        };
        let r = c.map.with_stroke("Platzierungsregeln ausführen", |m| m.run_placement_rules(&rules, &o, None, clear, &mut trees, Some(&mut python)));
        stats(py, &r.map_err(err)?)
    })
}

/// Füllt eine Maske nach Prozenten, wie `scatterInMask.lua` im GE.
#[pyfunction(name = "scatterInMask")]
#[pyo3(signature = (preset, mask, *, target=None, fields=None))]
fn scatter_in_mask(py: Python<'_>, preset: Bound<'_, PyAny>, mask: &str, target: Option<String>, fields: Option<bool>) -> PyResult<Py<PyAny>> {
    let preset = self::preset(&preset)?;
    // In einer Regel gelten Sperren und Zielgruppe aus dem Fenster.
    let mut o = RULE.with_borrow(|r| r.last().map(|r| r.1.clone())).unwrap_or_default();
    o.target = target.unwrap_or(o.target);
    o.skip_fields = fields.map_or(o.skip_fields, |f| !f);
    ctx(|c| {
        let id = mask_id(c, mask)?;
        let mask = c.map.placement_masks().into_iter().find(|m| m.file_id == id).expect("eben gefunden").name;
        prepare(c, [&preset])?;
        let mut trees = c.map.tree_index(&o, &[&preset]);
        let rules = [Rule::new(&mask, preset)];
        let r = c.map.with_stroke("Prozedurale Platzierung", |m| m.run_placement_rules(&rules, &o, None, false, &mut trees, None));
        stats(py, &r.map_err(err)?)
    })
}

/// Setzt an jeden Punkt genau einen Baum, die Art nach Prozenten gewählt.
#[pyfunction(name = "placeTreesAt")]
#[pyo3(signature = (preset, points, *, target=None))]
fn place_trees_at(preset: Bound<'_, PyAny>, points: Vec<Vec<f32>>, target: Option<String>) -> PyResult<usize> {
    let preset = self::preset(&preset)?;
    let points = ground_points(points)?;
    let mut o = RULE.with_borrow(|r| r.last().map(|r| r.1.clone())).unwrap_or_default();
    o.target = target.unwrap_or(o.target);
    ctx(|c| {
        prepare(c, [])?;
        let mut trees = c.map.tree_index(&o, &[&preset]);
        let s = c.map.with_stroke("Prozedurale Platzierung", |m| m.place_trees_at(&preset, &points, &o, &mut trees)).map_err(err)?;
        match s.skipped.first() {
            Some(why) => Err(PyRuntimeError::new_err(why.clone())),
            None => Ok(s.trees),
        }
    })
}

/// Stärke einer Maske an Welt-x/z, 0–1.
#[pyfunction(name = "getPlacementMaskAt")]
fn get_placement_mask_at(mask: &str, x: f32, z: f32) -> PyResult<f32> {
    ctx(|c| {
        let id = mask_id(c, mask)?;
        c.map.load_plane(id).map_err(err)?;
        Ok(mask_at(c, id, Vec2::new(x, z)))
    })
}

/// Verstreute Punkte in einer Maske; halbe Stärke ergibt halb so viele.
#[pyfunction(name = "getPlacementMaskPoints")]
#[pyo3(signature = (mask, spacing, *, jitter=1.0, seed=1))]
fn get_placement_mask_points(mask: &str, spacing: f32, jitter: f32, seed: u32) -> PyResult<Vec<(f32, f32)>> {
    if !(spacing.is_finite() && spacing >= 0.1) || !(0.0..=1.0).contains(&jitter) {
        return Err(PyValueError::new_err("spacing ab 0.1, jitter zwischen 0 und 1"));
    }
    ctx(|c| {
        let id = mask_id(c, mask)?;
        c.map.load_plane(id).map_err(err)?;
        let geo = c.map.terrain_geo().ok_or_else(|| PyRuntimeError::new_err("Die Map hat kein Terrain"))?;
        let (center, half) = (Vec2::new(geo.origin.x, geo.origin.z), geo.size * 0.5);
        let (lo, hi) = (((center - half) / spacing).floor(), ((center + half) / spacing).floor());
        let mut out = Vec::new();
        for j in lo.y as i64..=hi.y as i64 {
            for i in lo.x as i64..=hi.x as i64 {
                let at = |salt: u32| 0.5 + (hash01(i, j, seed.wrapping_mul(31) ^ salt) - 0.5) * jitter;
                let p = Vec2::new(i as f32 + at(1), j as f32 + at(2)) * spacing;
                if hash01(i, j, seed.wrapping_mul(31) ^ 3) < mask_at(c, id, p) {
                    out.push((p.x, p.y));
                }
            }
        }
        Ok(out)
    })
}

/// Regel, für die das Skript gerade läuft.
#[pyfunction(name = "getPlacementRule")]
fn get_placement_rule(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let current = RULE.with_borrow(|r| r.last().cloned());
    let (r, o) = current.ok_or_else(|| PyRuntimeError::new_err("getPlacementRule gibt es nur im Python-Skript einer Platzierungsregel"))?;
    to_py(py, &json!({ "name": r.preset.name, "mask": r.mask, "preset": preset_dict(&r.preset), "target": o.target }))
}

functions!(
    place_procedural,
    get_placement_trees,
    get_placement_masks,
    create_placement_mask,
    delete_placement_mask,
    paint_placement_mask,
    get_placement_rules,
    create_placement_rule,
    set_placement_rule,
    delete_placement_rule,
    run_placement_rules,
    scatter_in_mask,
    place_trees_at,
    get_placement_mask_at,
    get_placement_mask_points,
    get_placement_rule,
);
