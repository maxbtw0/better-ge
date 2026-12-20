//! Only catalog-checked, unanimous replacements in safe fields can run unattended.
use super::*;

const MIN_SUPPORT: usize = 5;

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Database {
    pub entries: BTreeMap<String, Rule>,
    pub parameters: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Rule {
    pub targets: BTreeMap<String, usize>,
    pub examples: Vec<String>,
}

impl Rule {
    fn unanimous(&self) -> Option<&str> {
        let (target, count) = self.targets.first_key_value()?;
        (self.targets.len() == 1 && *count >= MIN_SUPPORT).then_some(target.as_str())
    }
}

pub(super) fn path(doc: &Document, n: i3dxml::NodeId) -> String {
    let mut tags = vec![doc.tag(n)];
    let mut p = doc.parent(n);
    while let Some(node) = p {
        tags.push(doc.tag(node));
        p = doc.parent(node);
    }
    tags.reverse();
    tags.join(".")
}

impl Database {
    // Match an explicit spelling change only when both declarations agree
    // on type, parameter group and array dimension in the same shader.
    pub(super) fn shader(&mut self, shader: &str, before: &Document, after: &Document) {
        let signatures = |doc: &Document| {
            doc.iter_tag("Parameter")
                .filter_map(|n| {
                    let name = doc.get_raw(n, "name")?;
                    let signature = (
                        doc.get_raw(n, "type")?.to_owned(),
                        doc.get_raw(n, "group")?.to_owned(),
                        doc.get_raw(n, "arraySize").unwrap_or("1").to_owned(),
                    );
                    Some((name.to_owned(), signature))
                })
                .collect::<BTreeMap<_, _>>()
        };
        let (old, new) = (signatures(before), signatures(after));
        for (name, signature) in &old {
            let Some(prefix) = name.strip_suffix("Position") else {
                continue;
            };
            let dest = format!("{prefix}Pos");
            if !new.contains_key(name)
                && !old.contains_key(&dest)
                && new.get(&dest) == Some(signature)
            {
                self.parameters
                    .entry(shader.into())
                    .or_default()
                    .insert(name.clone(), dest);
            }
        }
    }

    pub fn scene(&self, doc: &mut Document, log: &mut Vec<String>) {
        if self.parameters.is_empty() {
            return;
        }
        let shaders = doc
            .iter_tag("File")
            .filter_map(|n| {
                Some((
                    doc.get_raw(n, "fileId")?.to_owned(),
                    self.parameters
                        .get(doc.get_raw(n, "filename")?.strip_prefix("$data/")?)?,
                ))
            })
            .collect::<BTreeMap<_, _>>();
        let mut counts = BTreeMap::new();
        for m in doc.iter_tag("Material").collect::<Vec<_>>() {
            let Some(rules) = doc
                .get_raw(m, "customShaderId")
                .and_then(|id| shaders.get(id))
            else {
                continue;
            };
            let children = doc
                .children(m)
                .filter(|&n| doc.tag(n) == "CustomParameter")
                .collect::<Vec<_>>();
            for &n in &children {
                let Some((from, to)) = doc
                    .get_raw(n, "name")
                    .and_then(|name| rules.get_key_value(name))
                else {
                    continue;
                };
                if children
                    .iter()
                    .any(|&p| doc.get_raw(p, "name") == Some(to.as_str()))
                {
                    continue;
                }
                doc.set(n, "name", to);
                *counts.entry((from, to)).or_insert(0usize) += 1;
            }
        }
        for ((from, to), count) in counts {
            log.push(format!(
                "Katalogregel – {count} Shaderparameter {from} → {to}"
            ));
        }
    }

    pub(super) fn derive(&mut self, source: &str, targets: &BTreeMap<String, BTreeSet<String>>) {
        let Some((_, old)) = source.split_once(" · ") else {
            return;
        };
        if targets.keys().all(|v| v == old)
            || targets.values().map(BTreeSet::len).sum::<usize>() < 2
        {
            return;
        }
        self.entries.insert(
            source.into(),
            Rule {
                targets: targets.iter().map(|(v, s)| (v.clone(), s.len())).collect(),
                examples: targets
                    .values()
                    .flat_map(|s| s.iter().take(2).cloned())
                    .collect(),
            },
        );
    }

    fn lookup(&self, doc: &Document, key: &str) -> Option<&Rule> {
        if let Some(t) = doc.get_raw(doc.root(), "type") {
            if let Some(rule) = self.entries.get(&format!("[{t}] {key}")) {
                if rule.unanimous().is_some() || rule.targets.len() > 1 {
                    return Some(rule);
                }
            }
        }
        self.entries.get(key)
    }
}

impl Catalog {
    fn approved(&self, key: &str, old: &str, new: &str) -> bool {
        if old == new || old.is_empty() || old.starts_with('$') {
            return false;
        }
        if key.ends_with("#template") && (key.starts_with("sounds.") || key.contains(".sounds.")) {
            return self.sounds.contains(new) && !self.sounds.contains(old);
        }
        if key.ends_with(".storeData.category") {
            return self
                .groups
                .get("Shop-Kategorien")
                .is_some_and(|s| s.contains(new) && !s.contains(old));
        }
        if key.ends_with("#materialTemplateName") {
            let valid = |s: &str| {
                self.groups
                    .get("Materialvorlagen")
                    .is_some_and(|g| g.iter().any(|e| e.split_whitespace().next() == Some(s)))
            };
            return valid(new) && !valid(old);
        }
        false
    }
    pub fn rule_summary(&self) -> String {
        let mut automatic = 0;
        let mut conflicts = 0;
        for (src, r) in &self.rules.entries {
            if r.targets.len() > 1 {
                conflicts += 1;
            }
            if let (Some((key, old)), Some(to)) = (src.split_once(" · "), r.unanimous()) {
                if self.approved(key.split_once("] ").map_or(key, |v| v.1), old, to) {
                    automatic += 1;
                }
            }
        }
        format!(
            "{} Regeln · {automatic} automatisch · {conflicts} mit Konflikten · {} Shaderzuordnungen",
            self.rules.entries.len(),self.rules.parameters.values().map(BTreeMap::len).sum::<usize>()
        )
    }
    pub fn apply_rules(&self, doc: &mut Document, log: &mut Vec<String>) {
        if self.rules.entries.is_empty() {
            return;
        }
        for n in doc.iter().collect::<Vec<_>>() {
            let mut fields = Vec::new();
            for attr in ["template", "materialTemplateName"] {
                if let Some(old) = doc.get_raw(n, attr) {
                    fields.push((
                        format!("{}#{attr}", path(doc, n)),
                        Some(attr),
                        n,
                        old.to_owned(),
                    ));
                }
            }
            if doc.tag(n) == "category" {
                for &id in doc.child_nodes(n) {
                    if let Some(old) = doc.text(id) {
                        fields.push((path(doc, n), None, id, old.trim().to_owned()));
                    }
                }
            }
            for (key, attr, id, old) in fields {
                let Some(rule) = self.rules.lookup(doc, &format!("{key} · {old}")) else {
                    continue;
                };
                let Some(new) = rule.unanimous().filter(|v| self.approved(&key, &old, v)) else {
                    let msg =
                        format!("Prüfen – uneindeutige oder unbestätigte Regel für {key} · {old}");
                    if !log.contains(&msg) {
                        log.push(msg);
                    }
                    continue;
                };
                if let Some(attr) = attr {
                    doc.set(id, attr, new);
                } else {
                    doc.set_text(id, new);
                }
                log.push(format!(
                    "Katalogregel – {key} · {old} → {new} ({} Belege)",
                    rule.targets[new]
                ));
            }
        }
    }
    pub fn proposed_file(
        &self,
        doc: &Document,
        n: i3dxml::NodeId,
        key: &str,
        name: &str,
    ) -> Option<&str> {
        let rule = self
            .rules
            .lookup(doc, &format!("{}#{key} · {name}", path(doc, n)))?;
        if rule.targets.len() != 1 {
            return None;
        }
        let (target, support) = rule.targets.first_key_value()?;
        let rel = target.strip_prefix("$data/")?;
        (*support >= 2
            && self.files.contains(rel)
            && !rel.contains([':', '\\'])
            && rel.split('/').all(|c| !matches!(c, "" | "." | "..")))
        .then_some(rel)
    }
}

pub(super) fn cache_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("bettereditor/converter/learned-v1.json"))
}

pub(super) fn persist(data: &Path, old: &Path, db: &Database) -> Result<()> {
    let path = cache_path().ok_or("Cache-Verzeichnis fehlt")?;
    save_json(&path, &(stamp(data)?, stamp(old)?, db))
}

pub(super) fn restore(data: &Path, old: &Path) -> Database {
    let read = || -> Option<Database> {
        let bytes = fs::read(cache_path()?).ok()?;
        let (a, b, db): (Stamp, Stamp, Database) = serde_json::from_slice(&bytes).ok()?;
        (stamp(data).ok()? == a && stamp(old).ok()? == b).then_some(db)
    };
    read().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shader_aliases_preserve_values_and_require_matching_signatures() -> Result<()> {
        let old = Document::parse(
            r#"<CustomShader><Parameter name="scrollPosition" type="float4" group="scroll"/></CustomShader>"#,
        )?;
        let mut db = Database::default();
        let key = "shaders/vehicleShader.xml";
        for (ty, expected) in [("float3", false), ("float4", true)] {
            let new =
                Document::parse(old.write().replace("Position", "Pos").replace("float4", ty))?;
            db.shader(key, &old, &new);
            let mut scene = Document::parse(
                r#"<i3D><File fileId="1" filename="$data/shaders/vehicleShader.xml"/><Material customShaderId="1"><CustomParameter name="scrollPosition" value="0 1 2 3"/></Material></i3D>"#,
            )?;
            db.scene(&mut scene, &mut vec![]);
            assert_eq!(
                scene
                    .write()
                    .contains(r#"name="scrollPos" value="0 1 2 3""#),
                expected
            );
        }
        Ok(())
    }
    #[test]
    fn only_unanimous_verified_rules_apply() -> Result<()> {
        let mut index = Catalog::default();
        index.sounds.insert("new".into());
        let key = "vehicle.sounds.work#template · OLD";
        for (n, other, expect) in [(4, false, false), (5, true, false), (5, false, true)] {
            let mut entries = BTreeMap::new();
            entries.insert("new".into(), (0..n).map(|v| format!("v{v}")).collect());
            if other {
                entries.insert("OLD".into(), BTreeSet::from(["unchanged".into()]));
            }
            index.rules.derive(key, &entries);
            let mut xml = Document::parse(
                r#"<vehicle><sounds><work template="OLD"/></sounds><custom template="OLD"/></vehicle>"#,
            )?;
            index.apply_rules(&mut xml, &mut vec![]);
            assert_eq!(xml.write().contains("template=\"new\""), expect);
            assert!(xml.write().contains("custom template=\"OLD\""));
        }
        let mut xml =
            Document::parse(r#"<vehicle><sounds><work template="OLD"/></sounds></vehicle>"#)?;
        index.sounds.clear();
        index.apply_rules(&mut xml, &mut vec![]);
        assert!(xml.write().contains("OLD"));
        Ok(())
    }
}
