use super::*;

/// Nur lesend über die Referenzmap: Was meldet die Prüfung?
#[test]
#[ignore = "braucht mapUS.i3d (BETTERGE_MAP) und das Basegame"]
fn basegame_map() {
    let path = std::env::var("BETTERGE_MAP").expect("BETTERGE_MAP");
    let mut map = MapDocument::open(path).unwrap();
    map.load_heightmap().unwrap();
    let t = std::time::Instant::now();
    let check = map.prepare_check(&CheckKind::ALL);
    println!("prepare {:?}, {} Oberflächen", t.elapsed(), check.surfaces.len());
    let report = check.run(&|_, _| true).unwrap();
    println!("fertig {:?}\ngeprüft {:?}\nBäume {} {:?}", t.elapsed(), report.checked, report.tree_count(), report.trees);
    for kind in CheckKind::ALL {
        let list: Vec<&Finding> = report.findings.iter().filter(|f| f.kind == kind).collect();
        println!("== {kind:?}: {}", list.len());
        for f in list.iter().take(60) {
            let path = f.node.map(|n| { let mut p = vec![map.name(n)]; let mut c = n; while let Some(q) = map.parent(c) { p.push(map.name(q)); c = q; } p.reverse(); p.join("/") });
            println!("{:?} {:?} {:?} {}", f.severity, f.offset, f.at, path.unwrap_or_default());
        }
    }
}
