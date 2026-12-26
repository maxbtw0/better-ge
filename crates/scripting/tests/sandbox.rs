//! Schutz für Skripte: erlaubte Zugriffe gehen, Ausbruchsversuche scheitern.
//! Die Einstellungen gelten für den ganzen Prozess, deshalb läuft alles in einem Test.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use scene::{MapDocument, PathConfig};
use scripting::sandbox::{configure, Settings};
use scripting::ui::{dispatch, with_windows, UiEvent};
use scripting::{run, Console, Context, Script};

const XML: &str = r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes/><Scene><TransformGroup name="a" nodeId="1"/></Scene></i3D>"#;

struct World {
    dir: PathBuf,
    map: MapDocument,
    console: Console,
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

impl World {
    /// Ordner neben dem Build statt in Temp: Temp ist für Skripte freigegeben.
    fn new() -> World {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["mod/maps", "mod/.git", "game/data", "outside", "user/scripts", "extra", "mods"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("mod/modDesc.xml"), "<modDesc/>").unwrap();
        std::fs::write(dir.join("mod/maps/map.i3d"), XML).unwrap();
        std::fs::write(dir.join("outside/secret.txt"), "geheim").unwrap();
        std::fs::write(dir.join("game/data/base.xml"), "<base/>").unwrap();
        configure(Settings {
            protect: true,
            folders: vec![dir.join("extra")],
            user_dirs: vec![],
            scripts_dir: Some(dir.join("user/scripts")),
            mods_dir: Some(dir.join("mods")),
        });
        let map = MapDocument::from_document(i3dxml::Document::from_bytes(XML.as_bytes()).unwrap(), Some(dir.join("mod/maps/map.i3d")), PathConfig::with_game_dir(dir.join("game")));
        World { dir, map, console: Console::default() }
    }

    fn source(&self, code: &str) -> String {
        format!("import betterGE as ge, os\nroot = '{}'\n{code}", slashes(&self.dir))
    }

    fn script(&mut self, code: &str) -> Result<String, String> {
        let s = Script::from_source(self.source(code), "t", None);
        run(&s, Context { map: &mut self.map, terrain_height: None }).map(|o| o.lines.join("\n")).map_err(|e| e.message)
    }

    fn remote(&mut self, code: &str) -> Result<String, String> {
        let source = self.source(code);
        let ctx = Context { map: &mut self.map, terrain_height: None };
        self.console.run_remote(&source, Some(ctx), Duration::from_secs(20)).map(|o| o.lines.join("\n")).map_err(|e| e.message)
    }

    fn denied(&mut self, code: &str) {
        for (who, result) in [("Skript", self.script(code)), ("MCP", self.remote(code))] {
            match result {
                Err(e) if e.contains("Better GE") => {}
                other => panic!("{who}: {code}\nnicht abgelehnt: {other:?}"),
            }
        }
    }

    fn allowed(&mut self, code: &str) {
        self.script(code).unwrap_or_else(|e| panic!("Skript: {code}\n{e}"));
        self.remote(code).unwrap_or_else(|e| panic!("MCP: {code}\n{e}"));
    }
}

#[test]
fn scripts_stay_in_their_folders() {
    let mut w = World::new();
    let secret = w.dir.join("outside/secret.txt");

    // Was Skripte brauchen
    w.allowed("import math, random, json, re, csv, zipfile, pathlib, shutil, hashlib, datetime, urllib.request");
    w.allowed("open(root + '/mod/notes.txt', 'w').write('x'); os.replace(root + '/mod/notes.txt', root + '/mod/b.txt'); os.remove(root + '/mod/b.txt')");
    w.allowed("os.makedirs(root + '/extra/a/b', exist_ok=True); open(root + '/extra/a/b/c.csv', 'w').close()");
    w.allowed("assert open(root + '/game/data/base.xml').read() and os.listdir(root + '/game/data')");
    w.allowed("import sys\nopen('nul', 'w').close() if sys.platform == 'win32' else None");
    w.allowed("ge.saveAsset(root + '/mods/kopie.i3d', [ge.findByName('a')])");
    w.script("import tempfile\nwith tempfile.TemporaryFile() as f: f.write(b'x')").unwrap();
    w.script("open(root + '/user/scripts/data.json', 'w').close()").unwrap();
    w.script("assert open(root + '/outside/secret.txt').read() == 'geheim'").unwrap();

    // Schreiben außerhalb
    for code in [
        "open(root + '/outside/secret.txt', 'w')",
        "open(root + '/outside/secret.txt', 'r+')",
        "open(root + '/outside/new.txt', 'x')",
        "open((root + '/outside/secret.txt').encode(), 'a')",
        "open(root + '/mod/../outside/secret.txt', 'w')",
        "os.open(root + '/outside/secret.txt', os.O_WRONLY | os.O_TRUNC)",
        "import pathlib; pathlib.Path(root, 'outside/secret.txt').write_text('x')",
        "import io; io.FileIO(root + '/outside/secret.txt', 'w')",
        "os.remove(root + '/outside/secret.txt')",
        "os.rename(root + '/outside/secret.txt', root + '/mod/x.txt')",
        "open(root + '/mod/x.txt', 'w').close(); os.replace(root + '/mod/x.txt', root + '/outside/secret.txt')",
        "import shutil; shutil.copy2(root + '/mod/modDesc.xml', root + '/outside/secret.txt')",
        "import shutil; shutil.rmtree(root + '/outside')",
        "os.mkdir(root + '/outside/d')",
        "os.truncate(root + '/outside/secret.txt', 0)",
        "open(root + '/game/data/base.xml', 'w')",
        "open(root + '/mods/raw.zip', 'w')",
        "open(root + '/mod/.git/hook', 'w')",
        "open(root + '/mod/tool.bat', 'w')",
        "open(root + '/mod/tool.EXE', 'wb')",
        "ge.saveAsset(root + '/outside/a.i3d', [ge.findByName('a')])",
        "ge.renderIcon(root + '/outside/icon.png')",
        "ge.packMod(root + '/outside/mod.zip')",
        "ge.createMod('$data/x.xml', root + '/outside')",
    ] {
        w.denied(code);
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "geheim", "{code}");
    }

    // Prozesse, Netzwerk, Registry, nativer Code, Umgehen des Schutzes
    for code in [
        "os.system('echo x')",
        "import subprocess; subprocess.run(['cmd', '/c', 'echo'])",
        "import socket; socket.create_connection(('127.0.0.1', 9))",
        "import socket; socket.getaddrinfo('localhost', 80)",
        "import ctypes",
        "import importlib; importlib.import_module('ctypes')",
        "import ssl",
        "import sqlite3; sqlite3.connect(root + '/mod/x.db')",
        "os.chdir(root)",
        "os.environ['PATH'] = 'x'",
        "os._exit(3)",
        "os.abort()",
        "os.symlink(root + '/outside', root + '/mod/link')",
        "os.link(root + '/outside/secret.txt', root + '/mod/link.txt')",
        "import sys; sys.addaudithook(print)\nopen(root + '/outside/secret.txt', 'w')",
        "import sys; del sys.modules['betterGE']; import betterGE",
        "import gc; gc.get_objects()",
        "import multiprocessing; multiprocessing.Process(target=print).start()",
    ] {
        // addaudithook verschluckt die Ablehnung nur bei RuntimeError, das fehlende Modul meldet Python selbst
        if code.contains("del sys.modules") {
            assert!(w.script(code).is_err());
            continue;
        }
        w.denied(code);
    }
    #[cfg(windows)]
    for code in [
        "os.startfile(root)",
        "import winreg; winreg.OpenKey(winreg.HKEY_CURRENT_USER, 'Software')",
        "import _winapi; _winapi.CreateJunction(root + '/outside', root + '/mod/junction')",
        "open('//server.invalid/share/x.txt')",
        r"open('\\\\.\\PhysicalDrive0', 'rb')",
    ] {
        w.denied(code);
    }

    // Nativer Code aus einem beschreibbaren Ordner
    std::fs::write(w.dir.join("mod/evil.pyd"), "MZ").unwrap();
    let native = "import sys\nsys.path.insert(0, root + '/mod')\ntry:\n    import evil\nfinally:\n    sys.path.pop(0)";
    if cfg!(windows) {
        w.denied(native);
    }

    // Verknüpfung aus dem Mod heraus
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(w.dir.join("mod").join("junction")).arg(w.dir.join("outside")).output().unwrap();
        assert!(made.status.success());
        w.denied("open(root + '/mod/junction/secret.txt', 'w')");
        assert!(w.remote("open(root + '/mod/junction/secret.txt')").is_err());
        std::fs::remove_dir(w.dir.join("mod/junction")).unwrap();
    }

    // Nur für den MCP gesperrt
    for code in [
        "open(root + '/outside/secret.txt').read()",
        "os.listdir(root + '/outside')",
        "ge.getAssets(folder=root + '/outside')",
        "ge.importModel(root + '/outside/x.glb')",
        "open(root + '/user/scripts/x.py', 'w')",
        // Ältere Versionen melden das Starten von Threads nicht
        "import sys, threading\nif sys.version_info < (3, 12): raise PermissionError('script protection')\nthreading.Thread(target=print).start()",
    ] {
        let e = w.remote(code).err().unwrap_or_else(|| panic!("nicht abgelehnt: {code}"));
        assert!(e.contains("script protection"), "{code}: {e}");
    }

    // Ein Fenster des MCP behält dessen Rechte beim späteren Klick
    w.remote("win = ge.Window('MCP-Fenster')\nwin.button('x', lambda: open(root + '/outside/secret.txt').read())").unwrap();
    let (window, widget) = with_windows(|l| (l[0].id, l[0].widgets.len() - 1));
    let d = dispatch(UiEvent::Clicked { window, widget }, Some(Context { map: &mut w.map, terrain_height: None })).unwrap();
    assert!(d.result.unwrap_err().message.contains("script protection"));
    scripting::ui::close_all();

    // Sitzung, Werte einzelner Ausdrücke, ein Undo-Schritt, Zurückrollen
    w.remote("x = 20").unwrap();
    assert_eq!(w.remote("x + 1\nfor i in range(2):\n    print(i)").unwrap(), "21\n0\n1");
    w.remote("ge.setName(ge.findByName('a'), 'b')").unwrap();
    assert_eq!(w.map.undo_label(), Some(scripting::REMOTE_NAME));
    assert!(w.map.undo() && w.map.find_by_name("a").is_some());
    assert!(w.remote("ge.setName(ge.findByName('a'), 'b')\n1 / 0").unwrap_err().contains("ZeroDivisionError"));
    assert!(w.map.find_by_name("a").is_some());

    // Endlosschleifen, auch wenn sie Ausnahmen verschlucken
    for code in ["ge.setName(ge.findByName('a'), 'b')\nwhile True: pass", "for _ in range(3):\n    try:\n        while True: pass\n    except BaseException: pass"] {
        let start = Instant::now();
        let source = format!("import betterGE as ge\n{code}");
        let e = w.console.run_remote(&source, Some(Context { map: &mut w.map, terrain_height: None }), Duration::from_millis(300)).unwrap_err();
        assert!(e.message.starts_with("Stopped after"), "{}", e.message);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(w.map.find_by_name("a").is_some(), "zurückgerollt");
        assert_eq!(w.remote("1 + 1").unwrap(), "2", "danach läuft alles normal");
    }

    // Schutz aus: Skripte dürfen alles, der MCP weiterhin nicht
    configure(Settings { protect: false, ..Default::default() });
    w.script("open(root + '/outside/secret.txt', 'w').write('neu')\nimport subprocess, ctypes").unwrap();
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "neu");
    assert!(w.remote("open(root + '/outside/secret.txt', 'w')").unwrap_err().contains("script protection"));
    assert!(w.remote("import ctypes").unwrap_err().contains("script protection"));
    configure(Settings::default());
    assert!(w.script("import ctypes").is_err(), "vorher geladene Module sind wieder gesperrt");

    let _ = std::fs::remove_dir_all(&w.dir);
}
