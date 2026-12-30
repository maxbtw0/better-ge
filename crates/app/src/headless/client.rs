use super::{daemon::Client, view, Result, HELP};
use base64::Engine;
use serde_json::{json, Value};
use std::path::Path;

/// Preflight the complete output set before rendering. Always create new files locally.
pub fn images(output: Option<String>, args: &Value, render: impl FnOnce() -> Result<Value>) -> Result<Value> {
    let path = std::path::absolute(output.ok_or("Missing --output NEW.png")?)?;
    let count = args["views"].as_u64().unwrap_or(1);
    if !(1..=8).contains(&count) {
        return Err("Expected 1..8 views".into());
    }
    let paths = super::path_config();
    if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("png"))
        || !path.parent().is_some_and(Path::is_dir)
        || paths.is_protected(&path)
    {
        return Err("Choose a PNG outside the protected game directory".into());
    }
    let stem = path.file_stem().unwrap().to_string_lossy();
    let files: Vec<_> = (1..=count)
        .map(|i| {
            if count == 1 {
                path.clone()
            } else {
                path.with_file_name(format!("{stem}-{i:02}.png"))
            }
        })
        .collect();
    if files.iter().any(|file| file.exists() || paths.is_protected(file)) {
        return Err("Choose new PNG filenames".into());
    }
    let mut result = render()?;
    let frames = if result.get("views").is_some() {
        result["views"].as_array_mut().ok_or("Missing views")?.as_mut_slice()
    } else {
        std::slice::from_mut(&mut result)
    };
    if files.len() != frames.len() {
        return Err("Unexpected number of images".into());
    }
    for (frame, file) in frames.iter_mut().zip(files) {
        let encoded = frame.as_object_mut().and_then(|o| o.remove("png")).ok_or("Missing PNG")?;
        let data = base64::engine::general_purpose::STANDARD.decode(encoded.as_str().ok_or("Invalid PNG")?)?;
        view::save_png(&file, &data)?;
        frame["output"] = json!(file);
    }
    Ok(result)
}

pub fn run(name: &str, pos: &[String], mut args: Value, output: Option<String>, patch: Option<String>) -> Result<()> {
    let c = Client::connect(name)?;
    let cmd = pos.first().ok_or(HELP)?.as_str();
    if output.is_some() && !matches!(cmd, "render" | "save") || patch.is_some() && cmd != "edit" {
        return Err(HELP.into());
    }
    let method = match (cmd, &pos[1..]) {
        ("open", [file]) => {
            args["path"] = json!(file);
            "open_document"
        }
        ("call", [method, body]) => {
            let value: Value = serde_json::from_str(body)?;
            args.as_object_mut()
                .unwrap()
                .extend(value.as_object().ok_or("Expected JSON object")?.clone());
            method.as_str()
        }
        ("call", [method]) => method.as_str(),
        ("render", []) => {
            let result = images(output, &args, || c.call("_render", &args))?;
            println!("{result}");
            return Ok(());
        }
        ("edit", []) => {
            let bytes = std::fs::read(patch.ok_or("Missing --patch FILE")?)?;
            args["edits"] = serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
            "edit_nodes"
        }
        ("save", []) => {
            args["output"] = json!(output.ok_or("Missing --output FILE")?);
            "save_as"
        }
        ("status", []) => "list_documents",
        ("close", []) => "close_document",
        ("stop", []) => "_stop",
        ("region", []) => "set_region",
        ("find", []) => "find_nodes",
        ("focus", []) => "set_camera",
        ("visible", []) => "visible_objects",
        ("validate", []) => "validate",
        ("nearby" | "relationships" | "undo" | "redo", []) => cmd,
        _ => return Err(HELP.into()),
    };
    println!("{}", c.call(method, &args)?);
    Ok(())
}
