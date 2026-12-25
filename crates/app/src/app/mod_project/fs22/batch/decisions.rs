//! Explicit, mod-local choices. Headless runs leave ambiguous references intact.
use super::*;
type Ask<'a> = Option<&'a Asker>;

/// `None` leaves everything as it is. `skip` describes that answer, it is always the last one.
pub(super) fn select(
    ask: Ask,
    title: String,
    detail: String,
    mut answers: Vec<Answer>,
    skip: Answer,
    recommended: Option<usize>,
) -> Result<Option<usize>> {
    let Some(asker) = ask else { return Ok(None) };
    let last = answers.len();
    answers.push(skip);
    let (i, _) = asker.ask(title, detail, answers, recommended.unwrap_or(last), false)?;
    Ok((i < last).then_some(i))
}

fn uses(doc: &Document, id: &str) -> String {
    let mut places = BTreeSet::new();
    for n in doc.iter().filter(|&n| doc.tag(n) != "i3dMapping") {
        for (attr, value) in doc.attrs(n) {
            if value.split_whitespace().any(|v| v == id) {
                let mut tags = vec![doc.tag(n)];
                let mut parent = doc.parent(n);
                while let Some(p) = parent {
                    tags.push(doc.tag(p));
                    parent = doc.parent(p);
                }
                tags.reverse();
                places.insert(format!("{}@{attr}", tags.join("/")));
            }
        }
    }
    if places.is_empty() {
        "keine direkte XML-Verwendung gefunden".into()
    } else {
        places.into_iter().collect::<Vec<_>>().join(", ")
    }
}

pub(super) fn describe(
    doc: &Document,
    id: &str,
    nodes: &BTreeSet<&str>,
    map: Option<&scene::MapDocument>,
) -> (String, Vec<String>) {
    let mut options = vec![];
    let mut targets = vec![];
    for node in nodes {
        let name = map.and_then(|m| m.node_by_index_path(node).map(|n| m.name(n)));
        if let Some(name) = name {
            options.push(node.to_string());
            targets.push(format!("{node} ({name})"));
        } else {
            targets.push(format!("{node} (nicht aufgelöst)"));
        }
    }
    (
        format!("{} · {}", targets.join(" / "), uses(doc, id)),
        options,
    )
}

// A stale second block can include unrelated settings (support, brakes).
// Only offer its removal when the other block has fully resolved joint paths.
pub(super) fn attachable(
    doc: &mut Document,
    scene_doc: &Document,
    file: &Path,
    paths: &PathConfig,
    ask: Ask,
    log: &mut Vec<String>,
) -> Result<()> {
    let blocks = doc
        .children(doc.root())
        .filter(|&n| doc.tag(n) == "attachable")
        .collect::<Vec<_>>();
    if blocks.len() != 2 {
        return Ok(());
    }
    let map = scene::MapDocument::from_document(scene_doc.clone(), None, paths.clone());
    let mut invalid = Vec::new();
    let mut summary = vec![file.display().to_string()];
    for (i, &block) in blocks.iter().enumerate() {
        let mut missing = BTreeSet::new();
        let mut joints = 0;
        for n in doc
            .descendants(block)
            .filter(|&n| doc.tag(n) == "inputAttacherJoint")
        {
            let Some(node) = doc.get_raw(n, "node") else {
                return Ok(());
            };
            for path in std::iter::once(node).chain(doc.get_raw(n, "topReferenceNode")) {
                if !path.contains('>')
                    || !path
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, '>' | '|'))
                {
                    return Ok(());
                }
                if map.node_by_index_path(path).is_none() {
                    missing.insert(path);
                }
            }
            joints += 1;
        }
        if joints == 0 {
            return Ok(());
        }
        let fields = doc
            .children(block)
            .map(|n| doc.tag(n))
            .collect::<Vec<_>>()
            .join(", ");
        let state = if missing.is_empty() {
            "Anschlusspfade vorhanden".to_string()
        } else {
            invalid.push((i, block));
            format!(
                "Fehlende Pfade {}",
                missing.into_iter().collect::<Vec<_>>().join(", ")
            )
        };
        summary.push(format!("Block {} · {fields} · {state}", i + 1));
    }
    log.push(format!(
        "Doppelte Anhängevorrichtung · {}",
        summary.join(" · ")
    ));
    if let [(i, block)] = invalid.as_slice() {
        let answer = Answer::new(
            format!("Fehlerhaften Block {} entfernen", i + 1),
            "Der andere Block passt zum Modell. Alle Einstellungen in diesem Block entfallen.",
        );
        if select(
            ask,
            "Doppelte Anhängevorrichtung".into(),
            summary.join("\n"),
            vec![answer],
            Answer::new("Beide Blöcke behalten", "Das Anhängen kann im Spiel fehlschlagen."),
            Some(0),
        )?
        .is_some()
        {
            doc.remove(*block)?;
            log.push(format!(
                "{} · Anhängeblock {} entfernt",
                file.display(),
                i + 1
            ));
        }
    }
    Ok(())
}

pub(super) fn mappings(
    doc: &mut Document,
    scene_doc: &Document,
    file: &Path,
    paths: &PathConfig,
    ask: Ask,
    log: &mut Vec<String>,
) -> Result<()> {
    let mut groups = BTreeMap::<String, BTreeMap<String, Vec<i3dxml::NodeId>>>::new();
    for n in doc.iter_tag("i3dMapping") {
        if let (Some(key), Some(node)) = (doc.get_raw(n, "id"), doc.get_raw(n, "node")) {
            groups
                .entry(key.into())
                .or_default()
                .entry(node.into())
                .or_default()
                .push(n);
        }
    }
    let mut map = None;
    for (id, group) in groups {
        for (node, entries) in &group {
            for &n in &entries[1..] {
                doc.remove(n)?;
                log.push(format!(
                    "{} · identisches Mapping entfernt · {id} → {node}",
                    file.display()
                ));
            }
        }
        if group.len() < 2 || ask.is_none() {
            continue;
        }
        let scene = map.get_or_insert_with(|| {
            scene::MapDocument::from_document(scene_doc.clone(), None, paths.clone())
        });
        let nodes = group.keys().map(String::as_str).collect();
        let (detail, options) = describe(doc, &id, &nodes, Some(scene));
        if options.is_empty() {
            continue;
        }
        let labels = options
            .iter()
            .map(|p| Answer::new(scene.name(scene.node_by_index_path(p).unwrap()), format!("Pfad {p}")))
            .collect::<Vec<_>>();
        // Only clear cases: one target exists at all, or one carries the name.
        let mut same = (0..labels.len()).filter(|&i| labels[i].label.eq_ignore_ascii_case(&id));
        let recommended = match (labels.len(), same.next(), same.next()) {
            (1, ..) => Some(0),
            (_, Some(i), None) => Some(i),
            _ => None,
        };
        if let Some(i) = select(
            ask,
            format!("Welches Teil ist „{id}“?"),
            format!("Der Name ist in {} mehrfach vergeben.\n{detail}", file.display()),
            labels,
            Answer::new("Offenlassen", "Beide Einträge bleiben wie im FS22-Mod."),
            recommended,
        )? {
            let chosen = &options[i];
            for (node, entries) in &group {
                if node != chosen {
                    doc.remove(entries[0])?;
                }
            }
            log.push(format!(
                "{} · Mapping gewählt · {id} → {chosen} · {detail}",
                file.display()
            ));
        }
    }
    Ok(())
}

// Shortlist from FS25 store combinations. Only suggest, never silently change a model.
fn candidates(source: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    match source {
        "claas/corio875FC/corio875FC.xml" | "johnDeere/header608C/header608C.xml" => &[
            (
                "caseIH/header4408/header4408.xml",
                "cornHeaders",
                "caseIH/axialFlow150/axialFlow150.xml",
            ),
            (
                "capello/diamant8/diamant8.xml",
                "cornHeaders",
                "claas/evion450/evion450.xml",
            ),
        ],
        "claas/corio1275C/corio1275C.xml" | "capello/diamant12/diamant12.xml" => &[(
            "geringhoff/northStar1230FB/northStar1230FB.xml",
            "cornHeaders",
            "claas/lexion8900/lexion8900.xml",
        )],
        "capello/helianthus12000/helianthus12000.xml" => &[(
            "geringhoff/sunLite40/sunLite40.xml",
            "specialHeaders",
            "claas/lexion8900/lexion8900.xml",
        )],
        "johnDeere/header625X/header625X.xml" => &[(
            "caseIH/terraFlex3020/terraFlex3020.xml",
            "cutters",
            "caseIH/axialFlow150/axialFlow150.xml",
        )],
        _ => &[],
    }
}

fn header(data: &Path, target: &str, category: &str, reference: &str) -> Option<String> {
    let load = |path: &str| read(&local(data, &format!("vehicles/{path}")).ok()?).ok();
    let doc = load(target)?;
    let store = doc.find(doc.root(), "storeData")?;
    let field = |tag: &str| catalog::value(&doc, doc.find(store, tag)?);
    let price = field("price")?.parse::<u32>().ok()?;
    if field("category")? != category
        || field("showInStore").as_deref() == Some("false")
        || price == 0
        || !doc
            .iter_tag("inputAttacherJoint")
            .any(|n| doc.get_raw(n, "jointType") == Some("cutter"))
    {
        return None;
    }
    let specs = doc.find(store, "specs")?;
    let width = catalog::value(&doc, doc.find(specs, "workingWidth")?)?;
    let model = load(reference)?;
    let path = format!("$data/vehicles/{target}");
    let listed = model
        .iter_tag("combination")
        .any(|n| shop_entry(&model, n) && model.get_raw(n, "xmlFilename") == Some(path.as_str()));
    listed.then(|| format!("{path} · {width} m · {category} · {price} €"))
}

type Shop = BTreeMap<String, Option<String>>;

fn shop_entry(doc: &Document, n: i3dxml::NodeId) -> bool {
    doc.parent(n).is_some_and(|p| {
        matches!(doc.tag(p), "specs" | "combinations")
            && doc.parent(p).is_some_and(|s| doc.tag(s) == "storeData")
    })
}

pub(super) fn shop_choices(
    plan: &Plan,
    paths: &PathConfig,
    ask: Ask,
    log: &mut Vec<String>,
) -> Result<Shop> {
    let root = plan.desc.parent().unwrap();
    let mut groups = BTreeMap::<String, BTreeSet<String>>::new();
    let mut existing = BTreeMap::<String, BTreeSet<String>>::new();
    let mut blocked = BTreeSet::new();
    for entry in plan
        .jobs
        .values()
        .flatten()
        .filter(|e| e.kind == Kind::Vehicle)
    {
        let doc = read(&root.join(&entry.path))?;
        let cutter = doc
            .iter_tag("attacherJoint")
            .any(|n| doc.get_raw(n, "jointType") == Some("cutter"));
        for n in doc.iter_tag("combination") {
            let Some(name) = doc.get_raw(n, "xmlFilename") else {
                continue;
            };
            let Some(rel) = name.strip_prefix("$data/vehicles/") else {
                continue;
            };
            if !shop_entry(&doc, n) {
                continue;
            }
            let file = entry.path.display().to_string();
            existing
                .entry(name.into())
                .or_default()
                .insert(file.clone());
            if (candidates(rel).is_empty() && rel != "capello/helianthus5700/helianthus5700.xml")
                || paths.data_dir.join("vehicles").join(rel).is_file()
            {
                continue;
            }
            groups.entry(name.into()).or_default().insert(file);
            if !cutter {
                blocked.insert(name.to_owned());
            }
        }
    }
    let mut choices = Shop::new();
    for (name, files) in groups {
        let mut labels = vec![];
        let mut targets = vec![];
        if !blocked.contains(&name) {
            for &(target, category, reference) in candidates(&name["$data/vehicles/".len()..]) {
                let path = format!("$data/vehicles/{target}");
                if existing
                    .get(&path)
                    .is_none_or(|used| used.is_disjoint(&files))
                {
                    if let Some(label) = header(&paths.data_dir, target, category, reference) {
                        labels.push(Answer::new("Durch FS25-Schneidwerk ersetzen", label));
                        targets.push(path);
                    }
                }
            }
        }
        let detail = format!(
            "{name}\n{}\n{}",
            files.iter().cloned().collect::<Vec<_>>().join(", "),
            if targets.is_empty() {
                "Kein weiterer geprüfter Ersatz. Nur die Shop-Empfehlung kann entfernt werden."
            } else {
                "Anschluss cutter und FS25-Shopdaten geprüft. Passform und Funktion im Spiel prüfen."
            }
        );
        log.push(format!(
            "Shop-Kombination · {} · {}",
            detail.replace('\n', " · "),
            labels.iter().map(|a| a.detail.as_str()).collect::<Vec<_>>().join(", ")
        ));
        labels.push(Answer::new("Shop-Empfehlung entfernen", "Fahrzeug und Anbaupunkte bleiben unverändert."));
        let skip = Answer::new("Offenlassen", "Der Verweis auf das fehlende Gerät bleibt stehen.");
        if let Some(i) = select(ask, "Empfohlenes Schneidwerk fehlt in FS25".into(), detail, labels, skip, Some(0))? {
            let target = targets.get(i).cloned();
            if let Some(t) = &target {
                existing.entry(t.clone()).or_default().extend(files);
            }
            log.push(format!(
                "Shop-Auswahl · {name} → {}",
                target.as_deref().unwrap_or("entfernt")
            ));
            choices.insert(name, target);
        }
    }
    Ok(choices)
}

pub(super) fn apply_shop(doc: &mut Document, choices: &Shop) -> Result<()> {
    for n in doc.iter_tag("combination").collect::<Vec<_>>() {
        if !shop_entry(doc, n) {
            continue;
        }
        if let Some(choice) = doc.get_raw(n, "xmlFilename").and_then(|v| choices.get(v)) {
            if let Some(target) = choice {
                doc.set(n, "xmlFilename", target);
            } else {
                doc.remove(n)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_choice_preserves_uses_and_collapses_duplicates() -> Result<()> {
        let mut doc = Document::parse(
            r#"<vehicle><hose node="arm"/><i3dMappings><i3dMapping id="arm" node="0>0"/><i3dMapping id="arm" node="0>0"/><i3dMapping id="arm" node="0>1"/></i3dMappings></vehicle>"#,
        )?;
        let scene = Document::parse(
            r#"<i3D><Scene><TransformGroup name="root" nodeId="1"><TransformGroup name="left" nodeId="2"/><TransformGroup name="right" nodeId="3"/></TransformGroup></Scene></i3D>"#,
        )?;
        let path = Path::new("test.xml");
        let paths = PathConfig::default();
        mappings(&mut doc, &scene, path, &paths, None, &mut vec![])?;
        assert_eq!(doc.iter_tag("i3dMapping").count(), 2);
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let Question { detail, reply, recommended, .. } = rx.recv().unwrap();
            assert!(
                detail.contains("0>0 (left)")
                    && detail.contains("0>1 (right)")
                    && detail.contains("vehicle/hose@node"),
                "{detail}"
            );
            assert_eq!(recommended, 2);
            reply.send((1, false)).unwrap();
        });
        mappings(&mut doc, &scene, path, &paths, Some(&Asker::new(tx, false)), &mut vec![])?;
        worker.join().unwrap();
        assert_eq!(doc.iter_tag("i3dMapping").count(), 1);
        assert!(doc.write().contains("0>1") && doc.write().contains("node=\"arm\""));
        Ok(())
    }

    #[test]
    fn automatic_mode_only_settles_clear_cases() -> Result<()> {
        let scene = Document::parse(
            r#"<i3D><Scene><TransformGroup name="root" nodeId="1"><TransformGroup name="arm" nodeId="2"/><TransformGroup name="right" nodeId="3"/></TransformGroup></Scene></i3D>"#,
        )?;
        let (tx, rx) = std::sync::mpsc::channel();
        let asker = Asker::new(tx, true);
        for (id, left) in [("arm", 1), ("other", 2)] {
            let mut doc = Document::parse(&format!(
                r#"<vehicle><i3dMappings><i3dMapping id="{id}" node="0>1"/><i3dMapping id="{id}" node="0>0"/></i3dMappings></vehicle>"#
            ))?;
            mappings(&mut doc, &scene, Path::new("a.xml"), &PathConfig::default(), Some(&asker), &mut vec![])?;
            assert_eq!(doc.iter_tag("i3dMapping").count(), left);
            assert!(doc.write().contains(r#"node="0>0""#));
        }
        assert!(rx.try_recv().is_err());
        assert_eq!(asker.decisions().len(), 2);
        Ok(())
    }

    #[test]
    fn stale_attacher_requires_an_explicit_choice() -> Result<()> {
        let mut doc = Document::parse(
            r#"<vehicle><attachable><inputAttacherJoint node="0>0"/></attachable>
            <attachable><inputAttacherJoint node="0>1"/><support/><brakeForce>0.08</brakeForce></attachable></vehicle>"#,
        )?;
        let scene = Document::parse(
            r#"<i3D><Scene><TransformGroup name="root" nodeId="1"><TransformGroup name="joint" nodeId="2"/></TransformGroup></Scene></i3D>"#,
        )?;
        let file = Path::new("tool.xml");
        let paths = PathConfig::default();
        attachable(&mut doc, &scene, file, &paths, None, &mut vec![])?;
        assert_eq!(doc.iter_tag("attachable").count(), 2);
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let Question { detail, reply, recommended, .. } = rx.recv().unwrap();
            assert!(detail.contains("brakeForce") && detail.contains("0>1"));
            assert_eq!(recommended, 0);
            reply.send((0, false)).unwrap();
        });
        attachable(&mut doc, &scene, file, &paths, Some(&Asker::new(tx, false)), &mut vec![])?;
        worker.join().unwrap();
        assert_eq!(doc.iter_tag("attachable").count(), 1);
        assert!(doc.write().contains("0>0"));
        Ok(())
    }

    #[test]
    fn shop_edits_only_affect_selected_recommendations() -> Result<()> {
        let mut doc = Document::parse(
            r#"<vehicle><storeData><specs><combination xmlFilename="old"/><combination xmlFilename="drop"/><combination xmlFilename="keep"/></specs></storeData><combination xmlFilename="drop"/></vehicle>"#,
        )?;
        apply_shop(
            &mut doc,
            &Shop::from([("old".into(), Some("new".into())), ("drop".into(), None)]),
        )?;
        let entries = doc
            .iter_tag("combination")
            .map(|n| doc.get_raw(n, "xmlFilename").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(entries, ["new", "keep", "drop"]);
        Ok(())
    }
}
