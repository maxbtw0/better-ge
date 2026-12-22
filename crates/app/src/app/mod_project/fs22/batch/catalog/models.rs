//! Pair moved models conservatively. Only mutual, unambiguous matches qualify.
use super::*;

fn normalized(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}
fn leaf(doc: &Document, tags: &[&str]) -> Option<String> {
    let id = tags.iter().try_fold(doc.root(), |n, t| doc.find(n, t))?;
    value(doc, id)
}

pub(super) fn scene(root: &Path, path: &str, doc: &Document) -> Option<PathBuf> {
    let name = leaf(doc, &["base", "filename"])
        .or_else(|| leaf(doc, &["filename"]))?
        .replace('\\', "/");
    if !name.ends_with(".i3d") {
        return None;
    }
    if let Some(rel) = name.strip_prefix("$data/") {
        return local(root, rel).ok();
    }
    let rel = Path::new(path).parent()?.join(name);
    local(root, rel.to_str()?).ok()
}

#[derive(Default)]
struct Model {
    path: String,
    root: String,
    brand: String,
    kind: String,
    category: String,
    names: BTreeSet<String>,
    specs: BTreeSet<String>,
    scene: Option<PathBuf>,
    nodes: BTreeSet<String>,
    materials: BTreeSet<String>,
}
impl Model {
    fn new(root: &Path, path: &str, doc: &Document) -> Self {
        let mut names = BTreeSet::new();
        if let Some(name) = Path::new(path).file_stem().and_then(|v| v.to_str()) {
            names.insert(normalized(name));
        }
        let mut specs = BTreeSet::new();
        if let Some(store) = doc.find(doc.root(), "storeData") {
            if let Some(n) = doc.find(store, "name") {
                for text in [value(doc, n), doc.get(n, "params").map(|v| v.into_owned())]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.starts_with('$'))
                {
                    names.insert(normalized(&text));
                }
            }
            if let Some(n) = doc.find(store, "specs") {
                for field in doc.children(n) {
                    if matches!(
                        doc.tag(field),
                        "power" | "maxSpeed" | "workingWidth" | "capacity" | "neededPower"
                    ) {
                        if let Some(v) = value(doc, field) {
                            specs.insert(format!("{}={v}", doc.tag(field)));
                        }
                    }
                }
            }
        }
        names.retain(|n| {
            n.len() >= 4 && !matches!(n.as_str(), "vehicle" | "placeable" | "tractor" | "trailer")
        });
        Self {
            path: path.into(),
            root: doc.tag(doc.root()).into(),
            brand: normalized(&leaf(doc, &["storeData", "brand"]).unwrap_or_default()),
            kind: doc.get_raw(doc.root(), "type").unwrap_or("").into(),
            category: leaf(doc, &["storeData", "category"]).unwrap_or_default(),
            scene: scene(root, path, doc),
            names,
            specs,
            ..Default::default()
        }
    }
    fn geometry(&mut self) {
        if let Some(doc) = self.scene.take().and_then(|p| Document::load(p).ok()) {
            for n in doc.iter() {
                if let Some(name) = doc.get_raw(n, "name").filter(|s| s.len() >= 4) {
                    match doc.tag(n) {
                        "Shape" | "TransformGroup" => {
                            self.nodes.insert(name.into());
                        }
                        "Material" => {
                            self.materials.insert(name.into());
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    fn score(&self, b: &Self) -> usize {
        if self.root != b.root || self.brand.is_empty() || self.brand != b.brand {
            return 0;
        }
        let name = !self.names.is_disjoint(&b.names);
        let shared = |a: &BTreeSet<String>, b: &BTreeSet<String>, min| {
            a.len() >= min
                && b.len() >= min
                && a.intersection(b).count() * 100 >= 65 * a.len().max(b.len())
        };
        let nodes = shared(&self.nodes, &b.nodes, 12);
        let materials = shared(&self.materials, &b.materials, 4);
        if !name && !(nodes && materials) {
            return 0;
        }
        50 * usize::from(name)
            + 25 * usize::from(nodes)
            + 20 * usize::from(materials)
            + 10 * usize::from(!self.kind.is_empty() && self.kind == b.kind)
            + 10 * usize::from(!self.category.is_empty() && self.category == b.category)
            + 5 * self.specs.intersection(&b.specs).count().min(3)
    }
}

fn candidates(
    root: &Path,
    folder: &Path,
    data: &Path,
    progress: &Progress,
    out: &mut Vec<Model>,
) -> Result<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(folder)? {
        progress.step()?;
        let e = entry?;
        let p = e.path();
        if e.file_type()?.is_dir() {
            candidates(root, &p, data, progress, out)?;
            continue;
        }
        if !e.file_type()?.is_file()
            || !p.extension().is_some_and(|s| s.eq_ignore_ascii_case("xml"))
        {
            continue;
        }
        let rel = p.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        if data.join(&rel).is_file() {
            continue;
        }
        if let Ok(doc) = read(&p) {
            if matches!(doc.tag(doc.root()), "vehicle" | "placeable") {
                out.push(Model::new(root, &rel, &doc));
            }
        }
    }
    Ok(())
}

pub(super) fn moved(
    index: &Catalog,
    old: &Path,
    data: &Path,
    progress: &Progress,
) -> Result<BTreeMap<String, String>> {
    let mut before = vec![];
    for group in ["vehicles", "placeables"] {
        candidates(old, &old.join(group), data, progress, &mut before)?;
    }
    let mut after = vec![];
    for path in &index.models {
        progress.step()?;
        if !old.join(path).is_file() {
            if let Ok(doc) = read(&data.join(path)) {
                after.push(Model::new(data, path, &doc));
            }
        }
    }
    for a in &mut before {
        if a.brand.is_empty() {
            continue;
        }
        let mut needed = false;
        for b in after
            .iter_mut()
            .filter(|b| a.root == b.root && a.brand == b.brand)
        {
            progress.step()?;
            b.geometry();
            needed = true;
        }
        if needed {
            a.geometry();
        }
    }
    let mut scores = vec![];
    for a in &before {
        for b in &after {
            let score = a.score(b);
            if score >= 55 {
                scores.push((score, &a.path, &b.path));
            }
        }
    }
    let mut result = BTreeMap::new();
    for &(score, a, b) in &scores {
        if score >= 70
            && !scores
                .iter()
                .any(|&(s, x, y)| (x == a || y == b) && (x != a || y != b) && s + 10 > score)
        {
            result.insert(b.clone(), a.clone());
        }
    }
    Ok(result)
}

// Compare only uniquely named materials and nodes. Never transplant numeric
// IDs between scenes. Different targets for one source remain visible.
pub(super) fn features(
    root: &Path,
    path: &str,
    model: &Document,
) -> Option<BTreeMap<String, BTreeMap<String, String>>> {
    let doc = Document::load(scene(root, path, model)?).ok()?;
    let files: BTreeMap<_, _> = doc
        .iter_tag("File")
        .filter_map(|n| Some((doc.get_raw(n, "fileId")?, doc.get_raw(n, "filename")?)))
        .collect();
    let mut result = BTreeMap::new();
    for n in doc.iter() {
        let tag = doc.tag(n);
        if !matches!(
            tag,
            "Material" | "Shape" | "TransformGroup" | "AnimationClip"
        ) {
            continue;
        }
        let Some(name) = doc.get_raw(n, "name") else {
            continue;
        };
        let key = format!("{tag}:{name}");
        let mut values = BTreeMap::new();
        if tag == "Material" {
            if let Some(shader) = doc
                .get_raw(n, "customShaderId")
                .and_then(|id| files.get(id))
            {
                values.insert(
                    "Shader".into(),
                    format!(
                        "{} / {}",
                        shader,
                        doc.get_raw(n, "customShaderVariation").unwrap_or("default")
                    ),
                );
            }
            for p in doc.children(n).filter(|&p| doc.tag(p) == "CustomParameter") {
                if let Some(v) = doc.get_raw(p, "name") {
                    values.insert(format!("Materialparameter {v}"), "vorhanden".into());
                }
            }
        }
        if let Some(mask) = doc.get_raw(n, "collisionMask") {
            values.insert("Kollision".into(), mask.into());
        }
        if let (Some(group), Some(mask)) = (
            doc.get_raw(n, "collisionFilterGroup"),
            doc.get_raw(n, "collisionFilterMask"),
        ) {
            values.insert("Kollision".into(), format!("{group} / {mask}"));
        }
        if result.insert(key.clone(), values).is_some() {
            result.insert(key, BTreeMap::new());
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moved_models_need_a_unique_partner() -> Result<()> {
        let dir = crate::references::tests::temp_dir("model_match");
        let (old, new) = (dir.join("old"), dir.join("new"));
        let mut index = Catalog::default();
        for folder in [&old, &new] {
            fs::create_dir_all(folder.join("vehicles"))?;
        }
        let xml = r#"<vehicle type="tractor"><storeData><brand>Brand</brand><name>Model 123</name><category>tractors</category></storeData></vehicle>"#;
        fs::write(old.join("vehicles/a.xml"), xml)?;
        for name in ["vehicles/b.xml", "vehicles/c.xml"] {
            fs::write(new.join(name), xml)?;
            index.models.insert(name.into());
        }
        let p = Progress::default();
        assert!(moved(&index, &old, &new, &p)?.is_empty());
        fs::write(new.join("vehicles/c.xml"), xml.replace("Brand", "Other"))?;
        assert_eq!(
            moved(&index, &old, &new, &p)?["vehicles/b.xml"],
            "vehicles/a.xml"
        );
        Ok(())
    }
}
