//! Unveränderter Rundweg durch echtes Blender für beliebige i3ds: `cargo run --release -p bridge --example
//! blender_sweep -- <datei.i3d>[#node] …`. Jede Datei muss einen leeren Plan ergeben (nur lesend, Ausgabe im
//! Temp-Ordner). `#node` beschränkt den Export auf den Teilbaum dieses Namens.

use std::process::Command;

fn main() {
    let game = std::path::Path::new(scene::paths::DEFAULT_GAME_DIR);
    let inst = match std::env::var_os("BGE_BLENDER") {
        Some(exe) => exe.into(),
        None => bridge::blender::installations(None, Some(game)).into_iter().next().expect("Blender").exe,
    };
    let base = std::env::temp_dir().join(format!("bge-sweep-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let boot = bridge::addon::install(&base).unwrap();
    let script = base.join("send.py");
    std::fs::write(&script, "import bpy\nimport better_ge_bridge as b\nprint('BGE_SENT', b.collect.send(bpy.context)[2:])\n").unwrap();
    let mut bad = 0;
    for (i, arg) in std::env::args().skip(1).enumerate() {
        let (file, node) = arg.split_once('#').map_or((arg.as_str(), None), |(f, n)| (f, Some(n)));
        let map = match scene::MapDocument::open(file) {
            Ok(m) => m,
            Err(e) => {
                println!("ÜBERSPRUNGEN {arg}: {e}");
                continue;
            }
        };
        let roots: Vec<_> = node.map(|n| map.find_by_name(n).expect("Node")).into_iter().collect();
        let dir = base.join(format!("s{i}"));
        let (session, man) = bridge::export(&map, &roots, &dir, "sweep").unwrap();
        let t = std::time::Instant::now();
        let out = Command::new(&inst)
            .args(["-b", "--factory-startup", "--python-exit-code", "1", "--python"])
            .arg(&boot)
            .arg("--python")
            .arg(&script)
            .args(["--", "--bge-package"])
            .arg(&dir)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        if !out.status.success() || log.contains("Traceback") || log.contains("nicht möglich") {
            println!("FEHLER {arg}\n{log}");
            bad += 1;
            continue;
        }
        let pkg = bridge::read_return(&session.return_dir().join("1")).unwrap();
        let plan = bridge::plan(&map, &session, &pkg).unwrap();
        let mut tags = std::collections::BTreeMap::new();
        man.nodes.iter().filter(|n| !n.proxy).for_each(|n| *tags.entry(n.tag.as_str()).or_insert(0) += 1);
        let ok = plan.is_empty() && plan.warnings.is_empty() && pkg.man.objects.len() == tags.values().sum::<usize>();
        println!(
            "{} {arg}: {tags:?}, {} Meshes, {} Splines, {:.1} s",
            if ok { "ok" } else { "ABWEICHUNG" },
            man.meshes.len(),
            man.curves.len(),
            t.elapsed().as_secs_f64()
        );
        if !ok {
            bad += 1;
            plan.lines.iter().take(12).for_each(|l| println!("   {}", l.text));
            plan.deletions.iter().take(5).for_each(|d| println!("   {}", d.label));
            plan.warnings.iter().take(12).for_each(|w| println!("   ! {w}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    let _ = std::fs::remove_dir_all(&base);
    std::process::exit((bad > 0) as i32);
}
