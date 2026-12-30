//! Windowless CLI and stateful stdio server. Rendering and Python are opt-in.
mod client;
mod convert;
mod daemon;
mod gpu;
mod maps;
mod objects;
mod project;
mod scene;
mod space;
mod tools;
mod view;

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
betterGE --headless convert FS22_MOD (--dry-run | --output FS25_NEW|FS25_NEW.zip) [--choices choices.json] [--keep-scripts] [--no-materials]
betterGE --headless render PATH --output NEW.png [--scene RELATIVE.i3d] [--size 1280x720] [--camera X,Y,Z,YAW,PITCH] [--look-at X,Y,Z] [--node ID] [--overview] [--ids] [--label-limit N] [--ungrouped] [--category bridge] [--highlight ID,ID | --detail ID]
betterGE --headless --mcp --root DIRECTORY [--render] [--write [--python]]
betterGE --headless start|serve --session NAME --root DIRECTORY [--write [--python]]
betterGE --headless --session NAME open PATH [--region X,Z,R] | status | render --output NEW.png | stop
betterGE --headless --session NAME convert FS22_MOD (--dry-run | --output FS25_NEW|FS25_NEW.zip) [--choices choices.json]
betterGE --headless --session NAME --mcp
Render options: --object-map | --semantic-map | --depth [--depth-range M], --views N --node ID, --auto-view, --baseline, --compare
PATH: .i3d, mod folder, modDesc.xml or mod ZIP. Output is always JSON. See docs/headless.md.";

struct Open {
    project: Project,
    scene: String,
    map: MapDocument,
    exported: Option<u64>,
    console: scripting::Console,
    view: Option<view::View>,
    region: Option<space::Region>,
    baseline: Option<(view::View, egui::ColorImage)>,
}

impl Open {
    fn info(&self, id: u64) -> Value {
        let mut v = scene::summary(&self.map);
        v["region"] = json!(self.region);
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
    rendering: bool,
    gpu: Option<gpu::Gpu>,
    prepared: Option<Box<gpu::Prepared>>,
    docs: BTreeMap<u64, Open>,
    next: u64,
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Expected non-empty {key}").into())
}

fn saved_config() -> Option<crate::config::AppConfig> {
    crate::config::config_path().and_then(|p| crate::config::AppConfig::load_from(&p).ok().flatten())
}

/// Paths of FS25 and the `data` folder of FS22, from the settings of the editor or detected.
fn game_folders() -> (PathConfig, PathBuf) {
    let paths = path_config();
    let old = saved_config()
        .map(|c| c.fs22_dir)
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| crate::config::detect_fs22(paths.data_dir.parent().unwrap_or(&paths.data_dir)));
    (paths, old.join("data"))
}

fn path_config() -> PathConfig {
    let mut paths = PathConfig::default();
    if let Some(config) = saved_config() {
        let configured = config.paths();
        paths.protected_dirs.extend(configured.protected_dirs);
        paths.data_dir = configured.data_dir;
    }
    paths
}

impl Session {
    fn new(root: &Path, write: bool, python: bool, rendering: bool) -> Result<Self> {
        if python && !write {
            return Err("--python also requires --write".into());
        }
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err("Expected a root directory".into());
        }
        let paths = path_config();
        Ok(Self {
            root,
            write,
            python,
            rendering: rendering || python,
            gpu: None,
            prepared: None,
            paths,
            docs: BTreeMap::new(),
            next: 1,
        })
    }

    fn render_batch(&mut self, args: &Value, cli: bool) -> Result<Value> {
        if args.get("region").is_some() {
            self.call("set_region", args)?;
        }
        self.view(
            if args.get("views").is_some() {
                "render_views"
            } else {
                "screenshot"
            },
            args,
            cli,
        )
    }

    fn view(&mut self, name: &str, args: &Value, cli: bool) -> Result<Value> {
        use base64::Engine;
        let id = args["document"].as_u64().ok_or("Expected integer document handle")?;
        let doc = self.docs.get_mut(&id).ok_or("Document is not open")?;
        let count = if name == "render_views" {
            args.get("views")
                .map(|v| v.as_u64().ok_or("Expected integer views"))
                .transpose()?
                .unwrap_or(4) as usize
        } else {
            1
        };
        if !(1..=8).contains(&count) {
            return Err("Expected 1..8 views".into());
        }
        let (baseline, compare) = (args["baseline"] == true, args["compare"] == true);
        if baseline || compare {
            if (baseline && compare)
                || count != 1
                || args["ids"] == true
                || args["mode"].as_str().is_some_and(|s| s != "color")
                || ["highlight", "category", "detail"].iter().any(|k| args.get(k).is_some())
            {
                return Err("Comparison needs a single unmarked color image".into());
            }
            if compare && doc.baseline.is_none() {
                return Err("Capture a baseline on this document first".into());
            }
        }
        let max = if cli { 4096 } else { 1568 };
        if self.gpu.is_none() {
            self.gpu = Some(gpu::Gpu::new()?);
        }
        let gpu = self.gpu.as_ref().unwrap();
        let reused = self.prepared.as_ref().is_some_and(|s| s.reusable(id, &doc.map, doc.region));
        if !reused {
            self.prepared = None;
            self.prepared = Some(Box::new(gpu::Prepared::load(gpu, id, &mut doc.map, doc.region)?));
        }
        let prepared = self.prepared.as_mut().unwrap();
        prepared.refresh(gpu, &doc.map);
        let mut v = if compare {
            doc.baseline.as_ref().unwrap().0
        } else {
            view::View::from_args(doc.view, prepared, &doc.map, args, max)?
        };
        if v.size.iter().any(|&s| s > max) {
            return Err("View too large for this client. Specify a smaller size".into());
        }
        let mut scores = None;
        if args["autoView"] == true && !compare {
            let (best, s) = v.best_view(gpu, prepared, &doc.map, args)?;
            v = best;
            scores = Some(s);
        }
        let result = match name {
            "get_camera" | "set_camera" => v.info(),
            "pick_pixel" => v.pick(gpu, prepared, &doc.map, args)?,
            "visible_objects" => v.visible(gpu, prepared, &doc.map, args)?,
            "screenshot" | "render_views" => {
                if count > 1
                    && args
                        .get("node")
                        .or(args.get("detail"))
                        .or(args.get("stableId"))
                        .or(args.get("lookAt"))
                        .is_none()
                {
                    return Err("Orbit views require node, detail or lookAt".into());
                }
                if count > 1 && args.get("camera").is_none() && v.camera.pitch.cos().abs() < 0.001 {
                    // A previous top-down overview would just rotate the same overhead image.
                    let pivot = v.camera.position + v.camera.forward() * v.camera.orbit_distance;
                    v.camera.pitch = -0.5;
                    v.camera.position = pivot - v.camera.forward() * v.camera.orbit_distance;
                }
                let mut frames = Vec::new();
                for i in 0..count {
                    let shot = if i == 0 { v } else { v.orbit(i, count) };
                    let (mut image, mut info) = shot.screenshot(gpu, prepared, &doc.map, args)?;
                    if let Some(s) = &scores {
                        info["candidatePixels"] = s.clone();
                    }
                    if compare {
                        let before = &doc.baseline.as_ref().unwrap().1;
                        let mut changed = 0usize;
                        for (a, b) in image.pixels.iter_mut().zip(&before.pixels) {
                            if a.r().abs_diff(b.r()).max(a.g().abs_diff(b.g())).max(a.b().abs_diff(b.b())) > 8 {
                                *a = a.lerp_to_gamma(egui::Color32::from_rgb(255, 60, 28), 0.7);
                                changed += 1;
                            } else {
                                *a = egui::Color32::from_gray(
                                    ((u16::from(a.r()) + u16::from(a.g()) + u16::from(a.b())) / 6) as u8,
                                );
                            }
                        }
                        info["changedPixels"] = json!(changed);
                    }
                    info["region"] = json!(doc.region);
                    info["assetsReused"] = json!(reused || i > 0);
                    info["png"] = json!(base64::engine::general_purpose::STANDARD.encode(view::png_bytes(&image)?));
                    if baseline {
                        doc.baseline = Some((shot, image));
                        info["baseline"] = json!(true);
                    }
                    frames.push(info);
                }
                if name == "render_views" {
                    json!({"views":frames})
                } else {
                    frames.pop().unwrap()
                }
            }
            _ => return Err("Unknown camera command".into()),
        };
        doc.view = Some(v);
        Ok(result)
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "get_camera" | "set_camera" | "screenshot" | "render_views" | "pick_pixel" | "visible_objects" if self.rendering => {
                return self.view(name, args, false)
            }
            "api_reference" if self.python => {
                let result = scripting::reference::lookup(args["search"].as_str().unwrap_or(""));
                return Ok(json!({"reference":result}));
            }
            "list_projects" => return project::list(&self.root, args),
            "inspect_conversion" => {
                let input = project::within(&self.root, Path::new(string(args, "path")?))?;
                return convert::run(&input, None, args);
            }
            "convert_mod" if self.write => {
                let input = project::within(&self.root, Path::new(string(args, "path")?))?;
                let output = self.root.join(string(args, "output")?);
                let parent = project::within(&self.root, output.parent().ok_or("Missing output folder")?)?;
                let output = parent.join(output.file_name().ok_or("Missing output name")?);
                return convert::run(&input, Some(&output), args);
            }
            "convert_mod" => return Err("Read-only session. Start with --write to convert mods".into()),
            "inspect_project" | "open_document" => {
                let mut project = Project::inspect(&self.root, string(args, "path")?)?;
                if name == "inspect_project" {
                    return Ok(project.info());
                }
                let requested = args.get("scene").map(|_| string(args, "scene")).transpose()?;
                let (scene, map) = project.open(requested, self.paths.clone(), self.rendering, &self.root)?;
                let id = self.next;
                self.next += 1;
                let doc = Open {
                    project,
                    scene,
                    map,
                    exported: None,
                    console: scripting::Console::default(),
                    view: None,
                    baseline: None,
                    region: space::Region::parse(&args["region"])?,
                };
                let info = doc.info(id);
                self.docs.insert(id, doc);
                return Ok(info);
            }
            "list_documents" => {
                return Ok(
                    json!({"root":self.root,"write":self.write,"python":self.python,"render":self.rendering,
                "documents":self.docs.iter().map(|(&id,doc)|doc.info(id)).collect::<Vec<_>>()}),
                )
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
            "nearby" | "relationships" => space::query(map, args, name == "relationships"),
            "set_region" if self.rendering => {
                let region = space::Region::parse(args.get("region").ok_or("Specify region or null")?)?;
                if region != doc.region {
                    doc.region = region;
                    doc.view = None;
                    doc.baseline = None;
                    if self.prepared.as_ref().is_some_and(|s| s.document == id) {
                        self.prepared = None;
                    }
                }
                Ok(doc.info(id))
            }
            "close_document" => {
                if doc.unexported() && args["discard"] != true {
                    return Err("Unexported changes. Use save_as or discard=true".into());
                }
                if self.prepared.as_ref().is_some_and(|s| s.document == id) {
                    self.prepared = None;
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
        let rendering = self.rendering;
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
                || tools::list(write, python, rendering),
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
    let mut named = None;
    let mut positional = Vec::new();
    let mut options = json!({});
    let (mut server, mut write, mut dry) = (false, false, false);
    let mut root = None;
    let mut patch = None;
    let mut output = None;
    let mut python = false;
    let mut rendering = false;
    let mut camera = json!({});
    let mut conversion = json!({});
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
            "--session" => named = Some(value()?),
            "--document" => options["document"] = json!(value()?.parse::<u64>()?),
            "--discard" => options["discard"] = json!(true),
            "--write" => write = true,
            "--region" | "--center" => {
                let raw = value()?;
                options[&a[2..]] = if a == "--region" && raw == "all" {
                    Value::Null
                } else {
                    json!(raw
                        .split(',')
                        .map(str::parse::<f32>)
                        .collect::<std::result::Result<Vec<_>, _>>()?)
                };
            }
            "--radius" => options["radius"] = json!(value()?.parse::<f32>()?),
            "--views" => camera["views"] = json!(value()?.parse::<u32>()?),
            "--auto-view" => camera["autoView"] = json!(true),
            "--baseline" | "--compare" => camera[&a[2..]] = json!(true),
            "--object-map" | "--semantic-map" | "--depth" => {
                if camera.get("mode").is_some() {
                    return Err("Select only one render mode".into());
                }
                camera["mode"] = json!(match a.as_str() {
                    "--object-map" => "objects",
                    "--semantic-map" => "semantic",
                    _ => "depth",
                });
            }
            "--depth-range" => camera["depthRange"] = json!(value()?.parse::<f32>()?),
            "--python" => python = true,
            "--render" => rendering = true,
            "--ids" | "--overview" => camera[&a[2..]] = json!(true),
            "--node" | "--detail" => camera[&a[2..]] = json!(value()?.parse::<u32>()?),
            "--highlight" => {
                camera["highlight"] = json!(value()?
                    .split(',')
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()?)
            }
            "--category" => camera["category"] = json!(value()?),
            "--label-limit" => camera["labelLimit"] = json!(value()?.parse::<u32>()?),
            "--ungrouped" => camera["grouped"] = json!(false),
            "--fov" | "--time" => camera[&a[2..]] = json!(value()?.parse::<f32>()?),
            "--ortho-height" => camera["orthoHeight"] = json!(value()?.parse::<f32>()?),
            "--size" => {
                camera["size"] = json!(value()?
                    .split(['x', 'X'])
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()?)
            }
            "--camera" | "--look-at" => {
                let key = if a == "--camera" { "camera" } else { "lookAt" };
                camera[key] = json!(value()?
                    .split(',')
                    .map(str::parse::<f32>)
                    .collect::<std::result::Result<Vec<_>, _>>()?);
            }
            "--input" => input_path = Some(value()?),
            "--timeout" => timeout = Some(value()?.parse::<u64>()?),
            "--dry-run" => dry = true,
            "--choices" => {
                let bytes = std::fs::read(value()?)?;
                conversion["choices"] = serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
            }
            "--keep-scripts" => conversion["keepScripts"] = json!(true),
            "--no-materials" => conversion["materials"] = json!(false),
            "--root" => root = Some(PathBuf::from(value()?)),
            "--output" => output = Some(value()?),
            "--patch" => patch = Some(value()?),
            "--name" | "--tag" | "--scene" => options[&a[2..]] = json!(value()?),
            "--offset" | "--limit" => options[&a[2..]] = json!(value()?.parse::<u64>()?),
            _ if a.starts_with('-') => return Err(format!("Unknown option {a}").into()),
            _ => positional.push(a),
        }
    }
    let converting = positional.first().is_some_and(|c| c == "convert");
    if converting {
        // Exactly one of preview and output, and none of the options of other commands.
        if server
            || positional.len() != 2
            || dry == output.is_some()
            || options != json!({})
            || camera != json!({})
            || patch.is_some()
            || root.is_some()
            || write
            || python
            || rendering
            || input_path.is_some()
            || timeout.is_some()
        {
            return Err(HELP.into());
        }
        let result = if let Some(name) = named {
            conversion["path"] = json!(positional[1]);
            let method = if dry { "inspect_conversion" } else { "convert_mod" };
            conversion["output"] = json!(output);
            daemon::Client::connect(&name)?.call(method, &conversion)?
        } else {
            let input = Path::new(&positional[1]).canonicalize()?;
            let output = output.map(std::path::absolute).transpose()?;
            convert::run(&input, output.as_deref(), &conversion)?
        };
        println!("{result}");
        return Ok(());
    }
    if conversion != json!({}) {
        return Err(HELP.into());
    }
    if let Some(name) = named {
        if input_path.is_some() || timeout.is_some() || dry || rendering {
            return Err(HELP.into());
        }
        if positional.len() == 1 && matches!(positional[0].as_str(), "serve" | "start") {
            if server || options != json!({}) || camera != json!({}) || patch.is_some() || output.is_some() {
                return Err(HELP.into());
            }
            let session = Session::new(&root.ok_or("Missing --root DIRECTORY")?, write, python, true)?;
            return if positional[0] == "serve" {
                daemon::serve(&name, session)
            } else {
                daemon::start(&name, &session)
            };
        }
        if root.is_some() || write || python {
            return Err("Session permissions are set at startup".into());
        }
        if server {
            if !positional.is_empty() || options != json!({}) || camera != json!({}) || output.is_some() || patch.is_some() {
                return Err(HELP.into());
            }
            return daemon::Client::connect(&name)?.proxy();
        }
        options.as_object_mut().unwrap().append(camera.as_object_mut().unwrap());
        return client::run(&name, &positional, options, output, patch);
    }
    if server {
        if !positional.is_empty()
            || camera != json!({})
            || input_path.is_some()
            || timeout.is_some()
            || output.is_some()
            || patch.is_some()
            || dry
            || options != json!({})
        {
            return Err(HELP.into());
        }
        return Session::new(
            &root.ok_or("Headless MCP requires --root DIRECTORY")?,
            write,
            python,
            rendering,
        )?
        .serve();
    }
    let [cmd, arg] = positional.as_slice() else {
        return Err(HELP.into());
    };
    if ["document", "discard", "radius", "center"]
        .iter()
        .any(|k| options.get(k).is_some())
        || camera["baseline"] == true
        || camera["compare"] == true
        || root.is_some()
        || rendering
        || (cmd != "render" && camera != json!({}))
        || write
        || python
        || (cmd != "edit" && (dry || patch.is_some()))
        || (cmd != "run" && (timeout.is_some() || input_path.is_some() || (cmd != "edit" && cmd != "render" && output.is_some())))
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
    let mut session = Session::new(base, cmd == "edit" || cmd == "run", cmd == "run", cmd == "render")?;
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
        "render" => {
            camera["document"] = info["document"].clone();
            client::images(output.take(), &camera, || session.render_batch(&camera, true))?
        }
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
