//! FS22 mods for FS25 without a window. The work happens in the converter of the editor (`mod_project::fs22`).
use std::path::Path;

use scene::mod_data::pack;
use serde_json::{json, Value};

use super::{project, Result};
use crate::app::unattended::{self, Options};

fn flag(args: &Value, key: &str, default: bool) -> Result<bool> {
    match &args[key] {
        Value::Null => Ok(default),
        Value::Bool(b) => Ok(*b),
        _ => Err(format!("Expected true or false for {key}").into()),
    }
}

/// `output` is a new mod folder or ZIP. Without it, nothing is written and the answer lists what can be chosen.
pub fn run(input: &Path, output: Option<&Path>, args: &Value) -> Result<Value> {
    let options = Options {
        choices: args["choices"].clone(),
        keep_scripts: flag(args, "keepScripts", false)?,
        materials: flag(args, "materials", true)?,
    };
    let (paths, old) = super::game_folders();
    let is_zip = |p: &Path| p.extension().is_some_and(|s| s.eq_ignore_ascii_case("zip"));
    if let Some(out) = output {
        let log = out.with_extension("conversion.log");
        if let Some(taken) = [out, &log].into_iter().find(|p| p.exists()) {
            return Err(format!("{} already exists. Choose a new name", taken.display()).into());
        }
        if !out.parent().is_some_and(Path::is_dir) {
            return Err("Missing output folder".into());
        }
        if paths.is_protected(out) {
            return Err("Protected output path".into());
        }
    }
    let unpacked;
    let desc = if is_zip(input) {
        unpacked = project::unpack(input)?;
        unpacked.root.join("modDesc.xml")
    } else if input.is_dir() {
        input.join("modDesc.xml")
    } else {
        input.to_path_buf()
    };
    if !desc.is_file() || !desc.file_name().is_some_and(|s| s.eq_ignore_ascii_case("modDesc.xml")) {
        return Err("Expected an FS22 mod folder, modDesc.xml or mod ZIP".into());
    }
    let Some(out) = output else {
        return unattended::convert(&desc, None, &paths, &old, &options);
    };
    let log = out.with_extension("conversion.log");
    let mut result;
    if is_zip(out) {
        // Beside the target, the temporary drive may be too small for a map.
        let dir = tempfile::Builder::new().prefix(".betterGE-").tempdir_in(out.parent().unwrap())?;
        let folder = dir.path().join(out.file_stem().ok_or("Missing output name")?);
        result = unattended::convert(&desc, Some(&folder), &paths, &old, &options)?;
        let packed = pack::pack(&folder, out, false, &paths, |_, _| true)?;
        std::fs::rename(folder.with_extension("conversion.log"), &log)?;
        result["files"] = json!(packed.files);
        result["bytes"] = json!(packed.bytes);
        result["skipped"] = json!(packed.skipped);
    } else {
        result = unattended::convert(&desc, Some(out), &paths, &old, &options)?;
        result["files"] = json!(pack::mod_files(out)?.0.len());
    }
    result["output"] = json!(out);
    result["report"] = json!(log.is_file().then_some(log));
    Ok(result)
}
