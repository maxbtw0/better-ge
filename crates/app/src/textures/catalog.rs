//! Offline: häufigste tatsächlich benutzte Basegame-Profile zuerst. Keine Shaderquellen.
use super::*;
#[test]
#[ignore = "FS25, schreibt nur target/shader-profiles.jsonl"]
fn generate_shader_profiles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let opts = || scene::OpenOptions {
        load_shapes: false,
        ..Default::default()
    };
    let map = MapDocument::open_with(&root.join("mapUS.i3d"), opts()).unwrap();
    let data = map.path_config().data_dir.clone();
    let mut stack = vec![data.clone()];
    let mut counts = std::collections::BTreeMap::new();
    let cache = ShaderCache::default();
    let mut totals = [0; 2];
    let mut docs = [0; 2];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("i3d")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            if !text.contains("vehicleShader") && !text.contains("placeableShader") {
                continue;
            }
            let Ok(doc) = MapDocument::open_with(&p, opts()) else {
                continue;
            };
            let mut used = [false; 2];
            for m in doc.materials() {
                let Some(f) = m.custom_shader_file.and_then(|id| doc.file(id)) else {
                    continue;
                };
                let index = match f.filename.as_str() {
                    "$data/shaders/vehicleShader.xml" => 0,
                    "$data/shaders/placeableShader.xml" => 1,
                    _ => continue,
                };
                let ms = cache
                    .material_shader(m, &|_| Some((f.filename.clone(), f.path.clone())))
                    .unwrap();
                let row =
                    serde_json::to_string(&preload::Profile::from_material(&ms).unwrap()).unwrap();
                *counts.entry(row).or_insert(0usize) += 1;
                totals[index] += 1;
                used[index] = true;
            }
            for i in 0..2 {
                docs[i] += usize::from(used[i]);
            }
        }
    }
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1));
    eprintln!(
        "Fahrzeuge / Placeables: {docs:?} Dateien, {totals:?} Materialien, {} / {} Profile",
        rows.iter()
            .filter(|r| r.0.contains("vehicleShader"))
            .count(),
        rows.iter()
            .filter(|r| r.0.contains("placeableShader"))
            .count()
    );
    let text = rows
        .into_iter()
        .map(|(row, _)| row + "\n")
        .collect::<String>();
    std::fs::write(root.join("target/shader-profiles.jsonl"), text).unwrap();
}
