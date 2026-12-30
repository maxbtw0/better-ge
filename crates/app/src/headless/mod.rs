//! Windowless CLI and stateful stdio server. Python is opt-in.
mod project;
mod scene;
mod tools;

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use ::scene::{MapDocument, PathConfig};
use project::Project;
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str =
    "betterGE --headless info|check|find PATH [--scene RELATIVE.i3d] [--name NAME] [--tag TAG] [--limit N] [--offset N]
betterGE --headless edit PATH --patch edits.json [--scene RELATIVE.i3d] (--dry-run | --output NEW.i3d|NEW.zip)
betterGE --headless run SCRIPT.py --input PATH [--scene RELATIVE.i3d] [--output NEW.i3d|NEW.zip] [--timeout SECONDS]
betterGE --headless --mcp --root DIRECTORY [--write [--python]]
PATH: .i3d, mod folder, modDesc.xml or mod ZIP. Output is always JSON. See docs/headless.md.";

struct Open {
    project: Project,
    scene: String,
    map: MapDocument,
    exported: Option<u64>,
    console: scripting::Console,
}

impl Open {
    fn info(&self, id: u64) -> Value {
        let mut v = scene::summary(&self.map);
        v["document"] = json!(id);
        v["path"] = json!(self.project.path);
        v["scene"] = json!(self.scene);
        v["unexported"] = json!(self.unexported());
        v["shapesLoaded"] = json!(self.map.shapes().is_some());
        v["terrainLoaded"] = json!(self.map.shared_heightmap().is_some());
        v
    }

    fn unexported(&self) -> bool {
        self.map.is_modified() && self.exported != Some(self.map.undo_id())
    }

    fn python(&mut self, root: &Path, code: &str, file: Option<&Path>, timeout: u64) -> Result<Value> {
        if !(1..=crate::mcp::MAX_TIMEOUT).contains(&timeout) {
            return Err("Timeout must be between 1 and 600 seconds".into());
        }
        let mut read = vec![root.to_path_buf()];
        if let Some(dir) = self.project.scratch() {
            read.push(dir.to_path_buf());
        }
        scripting::sandbox::configure_headless(read);
        let ctx = scripting::Context {
            map: &mut self.map,
            terrain_height: None,
        };
        let limit = std::time::Duration::from_secs(timeout);
        let result = match file {
            Some(path) => self.console.run_file(code, path, ctx, limit),
            None => self.console.run_remote(code, Some(ctx), limit),
        };
        match result {
            Ok(out) => Ok(json!({"output":crate::mcp::shorten(&out.lines.join("\n")),
                "modified":self.map.is_modified(),"unexported":self.unexported(),"undoId":self.map.undo_id()})),
            Err(e) => {
                Err(crate::mcp::shorten(&format!("{}\n{}\nScene edits rolled back.", e.lines.join("\n"), e.message)).into())
            }
        }
    }
}

struct Session {
    root: PathBuf,
    paths: PathConfig,
    write: bool,
    python: bool,
    docs: BTreeMap<u64, Open>,
    next: u64,
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Expected non-empty {key}").into())
}

impl Session {
    fn new(root: &Path, write: bool, python: bool) -> Result<Self> {
        if python && !write {
            return Err("--python also requires --write".into());
        }
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err("Expected a root directory".into());
        }
        let mut paths = PathConfig::default();
        if let Some(config) = crate::config::config_path().and_then(|p| crate::config::AppConfig::load_from(&p).ok().flatten()) {
            let configured = config.paths();
            paths.protected_dirs.extend(configured.protected_dirs);
            paths.data_dir = configured.data_dir;
        }
        Ok(Self {
            root,
            write,
            python,
            paths,
            docs: BTreeMap::new(),
            next: 1,
        })
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "api_reference" if self.python => {
                let result = scripting::reference::lookup(args["search"].as_str().unwrap_or(""));
                return Ok(json!({"reference":result}));
            }
            "list_projects" => return project::list(&self.root, args),
            "inspect_project" | "open_document" => {
                let mut project = Project::inspect(&self.root, string(args, "path")?)?;
                if name == "inspect_project" {
                    return Ok(project.info());
                }
                let requested = args.get("scene").map(|_| string(args, "scene")).transpose()?;
                let (scene, map) = project.open(requested, self.paths.clone(), self.python, &self.root)?;
                let id = self.next;
                self.next += 1;
                let doc = Open {
                    project,
                    scene,
                    map,
                    exported: None,
                    console: scripting::Console::default(),
                };
                let info = doc.info(id);
                self.docs.insert(id, doc);
                return Ok(info);
            }
            "list_documents" => {
                return Ok(json!({"root":self.root,"write":self.write,"python":self.python,
                "documents":self.docs.iter().map(|(&id,doc)|doc.info(id)).collect::<Vec<_>>()}))
            }
            _ => {}
        }
        let id = args["document"].as_u64().ok_or("Expected integer document handle")?;
        let doc = self.docs.get_mut(&id).ok_or("Document is not open")?;
        let map = &mut doc.map;
        match name {
            "get_scene_summary" => Ok(doc.info(id)),
            "find_nodes" => scene::search(map, args),
            "get_node" => scene::detail(map, &args["node"]),
            "list_resources" => Ok(scene::resources(map, args)),
            "validate" => Ok(scene::check(map, args)),
            "close_document" => {
                if doc.unexported() && args["discard"] != true {
                    return Err("Unexported changes. Use save_as or discard=true".into());
                }
                self.docs.remove(&id);
                Ok(json!({"closed":id}))
            }
            _ if !self.write => Err("Read-only session. Start with --write to enable edits and exports".into()),
            "edit_nodes" => scene::edit(map, args),
            "run_python" if self.python => {
                let timeout = args
                    .get("timeout")
                    .map(|v| v.as_u64().ok_or("Expected integer timeout"))
                    .transpose()?
                    .unwrap_or(crate::mcp::TIMEOUT);
                doc.python(&self.root, string(args, "code")?, None, timeout)
            }
            "undo" | "redo" => {
                let changed = if name == "undo" { map.undo() } else { map.redo() };
                Ok(json!({"changed":changed,"summary":doc.info(id)}))
            }
            "save_as" => {
                let out = doc.project.export(&self.root, &doc.scene, map, string(args, "output")?)?;
                doc.exported = Some(map.undo_id());
                Ok(out)
            }
            _ => Err("Unknown command".into()),
        }
    }

    fn serve(&mut self) -> Result<()> {
        let write = self.write;
        let python = self.python;
        let mut stdout = std::io::stdout().lock();
        // Keep edits, undo and save requests ordered, including pipelined input.
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Some(answer) = crate::mcp::stdio::dispatch(
                &line,
                "better-ge-headless",
                tools::INSTRUCTIONS,
                || tools::list(write, python),
                |name, args| self.call(name, args).map_err(|e| e.to_string()),
            ) {
                writeln!(stdout, "{answer}")?;
                stdout.flush()?;
            }
        }
        Ok(())
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let mut positional = Vec::new();
    let mut options = json!({});
    let (mut server, mut write, mut dry) = (false, false, false);
    let mut root = None;
    let mut patch = None;
    let mut output = None;
    let mut python = false;
    let mut input_path = None;
    let mut timeout = None;
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--headless" | "--json" => (),
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--mcp" => server = true,
            "--write" => write = true,
            "--python" => python = true,
            "--input" => input_path = Some(value()?),
            "--timeout" => timeout = Some(value()?.parse::<u64>()?),
            "--dry-run" => dry = true,
            "--root" => root = Some(PathBuf::from(value()?)),
            "--output" => output = Some(value()?),
            "--patch" => patch = Some(value()?),
            "--name" | "--tag" | "--scene" => options[&a[2..]] = json!(value()?),
            "--offset" | "--limit" => options[&a[2..]] = json!(value()?.parse::<u64>()?),
            _ if a.starts_with('-') => return Err(format!("Unknown option {a}").into()),
            _ => positional.push(a),
        }
    }
    if server {
        if !positional.is_empty()
            || input_path.is_some()
            || timeout.is_some()
            || output.is_some()
            || patch.is_some()
            || dry
            || options != json!({})
        {
            return Err(HELP.into());
        }
        return Session::new(&root.ok_or("Headless MCP requires --root DIRECTORY")?, write, python)?.serve();
    }
    let [cmd, arg] = positional.as_slice() else {
        return Err(HELP.into());
    };
    if root.is_some()
        || write
        || python
        || (cmd != "edit" && (dry || patch.is_some()))
        || (cmd != "run" && (timeout.is_some() || input_path.is_some() || (cmd != "edit" && output.is_some())))
    {
        return Err(HELP.into());
    }
    let input = if cmd == "run" {
        input_path.as_ref().ok_or("Missing --input PATH")?
    } else {
        arg
    };
    let input = Path::new(input).canonicalize()?;
    let mut base = input.parent().ok_or("Missing parent")?;
    if input.file_name().is_some_and(|s| s.eq_ignore_ascii_case("modDesc.xml")) {
        base = base.parent().unwrap_or(base);
    }
    let mut session = Session::new(base, cmd == "edit" || cmd == "run", cmd == "run")?;
    options["path"] = json!(input);
    if cmd == "info" && options.get("scene").is_none() {
        let info = session.call("inspect_project", &options)?;
        if info["scenes"].as_array().is_none_or(|a| a.len() != 1) {
            println!("{info}");
            return Ok(());
        }
    }
    let info = session.call("open_document", &options)?;
    options["document"] = info["document"].clone();
    let mut result = match cmd.as_str() {
        "info" => {
            let mut data = info;
            data["project"] = session.call("inspect_project", &options)?;
            data
        }
        "find" => session.call("find_nodes", &options)?,
        "check" => session.call("validate", &options)?,
        "run" => {
            let file = Path::new(arg).canonicalize()?;
            let source = std::fs::read_to_string(&file)?;
            let doc = session.docs.get_mut(&info["document"].as_u64().unwrap()).unwrap();
            doc.python(
                &session.root,
                source.trim_start_matches('\u{feff}'),
                Some(&file),
                timeout.unwrap_or(crate::mcp::TIMEOUT),
            )?
        }
        "edit" => {
            if dry == output.is_some() {
                return Err("Choose --dry-run or --output".into());
            }
            let bytes = std::fs::read(patch.ok_or("Missing --patch FILE")?)?;
            let edits: Value = serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
            options["edits"] = edits;
            options["dryRun"] = json!(dry);
            session.call("edit_nodes", &options)?
        }
        _ => return Err(HELP.into()),
    };
    if let Some(output) = output {
        options["output"] = json!(std::path::absolute(output)?);
        result["export"] = session.call("save_as", &options)?;
        result["unexported"] = json!(false);
    }
    println!("{result}");
    Ok(())
}
