//! Conversion without a window, for `--headless` and its MCP server. Every question takes the recommendation unless
//! the caller answered it. A preview does the same work, reports all decisions and writes nothing.
use super::*;
use scene::map_upgrade::{Kind as Layer, Proposal, Region, Target};
use serde_json::{json, Map, Value};
use std::sync::Mutex;

/// What the caller decides. `choices` has the form
/// `{"answers":{"<id>":1},"maps":{"<scene>":{"region":"mapEU","textures":{"<name>":"<target>"},"plants":{…}}}}`.
pub(crate) struct Options {
    pub choices: Value,
    pub keep_scripts: bool,
    pub materials: bool,
}

/// Lines of the report repeated in the answer. The full report lies beside the mod.
const MAX_LINES: usize = 100;

#[derive(Default)]
struct State {
    /// Choices not used yet. Leftovers are typing mistakes.
    answers: Map<String, Value>,
    maps: Map<String, Value>,
    decisions: Vec<Value>,
    seen: BTreeMap<String, usize>,
    reviews: Vec<Value>,
}

pub(super) struct Run {
    preview: bool,
    state: Mutex<State>,
}

fn object(value: Option<Value>, name: &str) -> Result<Map<String, Value>> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(format!("Expected an object in {name}").into()),
    }
}

fn known(map: &Map<String, Value>, name: &str) -> Result<()> {
    match map.keys().next() {
        Some(key) => Err(format!("Unknown entry {key} in {name}").into()),
        None => Ok(()),
    }
}

/// Stays the same between preview and conversion, whatever other answers change (FNV-1a).
fn id(title: &str, detail: &str) -> String {
    let hash = title.bytes().chain([0]).chain(detail.bytes()).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}")
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl Run {
    fn new(choices: &Value, preview: bool) -> Result<Self> {
        let mut all = object((!choices.is_null()).then(|| choices.clone()), "choices")?;
        let answers = object(all.remove("answers"), "answers")?;
        let maps = object(all.remove("maps"), "maps")?;
        known(&all, "choices")?;
        Ok(Self { preview, state: Mutex::new(State { answers, maps, ..Default::default() }) })
    }

    /// Chosen answer and whether the caller asked for it.
    pub fn answer(&self, title: &str, detail: &str, answers: &[Answer], recommended: usize) -> Result<(usize, bool)> {
        let mut state = self.state.lock().unwrap();
        let id = id(title, detail);
        // The same question can come up in several files.
        if let Some(&i) = state.seen.get(&id) {
            let chosen = state.decisions[i]["chosen"] == true;
            return Ok((state.decisions[i]["answer"].as_u64().unwrap_or_default() as usize, chosen));
        }
        let wanted = state.answers.remove(&id);
        let answer = match &wanted {
            None => recommended,
            Some(v) => v
                .as_u64()
                .map(|i| i as usize)
                .or_else(|| answers.iter().position(|a| v.as_str() == Some(a.label.as_str())))
                .filter(|&i| i < answers.len())
                .ok_or_else(|| format!("Answer {v} of {id} does not exist. Use 0..{} or the label", answers.len() - 1))?,
        };
        let index = state.decisions.len();
        state.seen.insert(id.clone(), index);
        state.decisions.push(json!({
            "id": id, "title": title, "detail": detail, "answer": answer, "recommended": recommended, "chosen": wanted.is_some(),
            "answers": answers.iter().map(|a| json!({"label": a.label, "detail": a.detail})).collect::<Vec<_>>(),
        }));
        Ok((answer, wanted.is_some()))
    }

    /// Applies the choices for the terrain of a map and records the result.
    pub fn review(&self, scene: &Path, p: &mut Proposal) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let scene = slashes(scene);
        let mut wanted = object(state.maps.remove(&scene), &scene)?;
        if let Some(region) = wanted.remove("region") {
            let found = Region::ALL.into_iter().find(|r| region.as_str() == Some(r.map()));
            p.set_region(found.ok_or_else(|| format!("Unknown region {region}. Use mapEU, mapUS or mapAS"))?);
        }
        for (kind, key) in [(Layer::Ground, "textures"), (Layer::Plant, "plants")] {
            for (name, target) in object(wanted.remove(key), key)? {
                let rows = (0..p.rows.len()).filter(|&i| p.rows[i].kind == kind && p.rows[i].name == name).collect::<Vec<_>>();
                if rows.is_empty() {
                    return Err(format!("{scene} has no entry {name} in {key}").into());
                }
                for i in rows {
                    let row = &p.rows[i];
                    let text = target.as_str().unwrap_or_default();
                    let fits = |t: &Target| match t {
                        Target::Keep => text == "keep",
                        Target::Remove => text == "none",
                        Target::Template(_) => p.target_name(row, *t) == text,
                    };
                    let found = p.choices(row).into_iter().find(fits);
                    p.rows[i].target = found.ok_or_else(|| format!("{target} is not possible for {name} in {key}"))?;
                }
            }
        }
        known(&wanted, &scene)?;
        let name = |row, t| match t {
            Target::Keep => "keep".to_owned(),
            Target::Remove => "none".to_owned(),
            t => p.target_name(row, t),
        };
        let list = |kind| {
            let rows = p.rows.iter().filter(|r| r.kind == kind);
            rows.map(|r| {
                json!({"name": r.name, "share": r.share, "target": name(r, r.target), "suggested": name(r, r.suggested),
                    "sure": r.sure, "lostStates": p.lost_states(r)})
            })
            .collect::<Vec<_>>()
        };
        let mut out = json!({"scene": scene, "region": p.region().map(), "textures": list(Layer::Ground), "plants": list(Layer::Plant)});
        if self.preview {
            // Whether an original can stay differs between plants, the rest is the same for all rows.
            for (kind, key) in [(Layer::Ground, "textureTargets"), (Layer::Plant, "plantTargets")] {
                let mut names = BTreeSet::new();
                for row in p.rows.iter().filter(|r| r.kind == kind) {
                    names.extend(p.choices(row).into_iter().map(|t| name(row, t)));
                }
                out[key] = json!(names);
            }
        }
        state.reviews.push(out);
        Ok(())
    }

    /// Before anything is written: all choices must have been used. `true` ends a preview.
    pub fn finish(&self) -> Result<bool> {
        let state = self.state.lock().unwrap();
        known(&state.answers, "answers, no such question came up")?;
        known(&state.maps, "maps, no such scene with terrain")?;
        Ok(self.preview)
    }
}

/// Converts `desc` to the new folder `dest`. Without `dest` only a preview.
pub(crate) fn convert(desc: &Path, dest: Option<&Path>, paths: &PathConfig, old: &Path, options: &Options) -> Result<Value> {
    let meta = read(desc)?;
    let version = meta.get_raw(meta.root(), "descVersion").and_then(|v| v.parse::<u32>().ok());
    if meta.tag(meta.root()) != "modDesc" {
        return Err("Invalid modDesc.xml".into());
    }
    if version.is_some_and(|v| v >= 91) {
        return Err("The mod is already made for FS25".into());
    }
    let mut plan = Plan::scan(desc)?;
    plan.keep_scripts = options.keep_scripts;
    let mut asker = Asker::new(std::sync::mpsc::channel().0, true);
    asker.unattended = Some(Run::new(&options.choices, dest.is_none())?);
    let (catalog, status) = match catalog::open(&paths.data_dir, old, false, &Default::default()) {
        Ok((index, status)) => (Some(index), status),
        Err(e) => (None, format!("Catalog not available: {e}")),
    };
    // A preview needs a target for the checks at the start, nothing is created there.
    let nowhere;
    let target = match dest {
        Some(d) => d,
        None => {
            nowhere = std::env::temp_dir().join(format!("FS25_betterGE_preview_{}", std::process::id()));
            &nowhere
        }
    };
    let report = plan.convert_to(target, paths, old, options.materials, Some(&asker), Choice::Keep, catalog.as_ref())?;
    let state = std::mem::take(&mut *asker.unattended.as_ref().unwrap().state.lock().unwrap());
    let lines = |prefix: &str, replaced: bool| {
        let found = report.lines().filter(|l| l.starts_with(prefix) && already_replaced(l) == replaced).collect::<Vec<_>>();
        json!({"total": found.len(), "items": found.into_iter().take(MAX_LINES).collect::<Vec<_>>()})
    };
    let count = |kind| plan.jobs.values().flatten().filter(|e| e.kind == kind).count();
    Ok(json!({
        "preview": dest.is_none(),
        "vehicles": count(Kind::Vehicle), "buildings": count(Kind::Building), "maps": count(Kind::Map), "scenes": plan.jobs.len(),
        "scripts": plan.scripts.iter().map(|s| &s.path).collect::<Vec<_>>(),
        "dependencies": plan.dependencies.keys().collect::<Vec<_>>(),
        "fs22Found": old.is_dir(), "catalog": status,
        "decisions": state.decisions, "terrain": state.reviews,
        "errors": lines(t!("Error – "), false), "replaced": lines(t!("Error – "), true), "checks": lines(t!("Check – "), false),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_come_from_the_choices() -> Result<()> {
        let answers = [Answer::new("Copy", ""), Answer::new("Keep", "")];
        let first = Run::new(&Value::Null, true)?;
        assert_eq!(first.answer("Missing", "a.dds", &answers, 0)?, (0, false));
        assert_eq!(first.answer("Missing", "a.dds", &answers, 0)?, (0, false));
        assert!(first.finish()?);
        let decisions = first.state.lock().unwrap().decisions.clone();
        assert_eq!(decisions.len(), 1);
        let key = decisions[0]["id"].as_str().unwrap();
        for value in [json!(1), json!("Keep")] {
            let run = Run::new(&json!({"answers": {key: value}}), false)?;
            assert!(run.finish().is_err(), "open answers are reported");
            assert_eq!(run.answer("Missing", "a.dds", &answers, 0)?, (1, true));
            assert_eq!(run.answer("Missing", "b.dds", &answers, 0)?, (0, false));
            assert!(!run.finish()?);
        }
        let wrong = Run::new(&json!({"answers": {key: 2}}), false)?;
        assert!(wrong.answer("Missing", "a.dds", &answers, 0).is_err());
        assert!(Run::new(&json!({"answer": {}}), false).is_err());
        Ok(())
    }
}
