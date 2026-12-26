//! Bettet das Programm-Icon in die Windows-EXE ein und bestimmt die Kennung des Shader-Caches.

use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};

/// Alles, was übersetzte Shader verändert: Shadercode, GSL-Übersetzer, Pipelines, Shader-XML-Leser, wgpu/Naga.
const SHADER_SOURCES: [&str; 6] = ["../render/src", "../assets/src/shader_xml.rs", "src/textures.rs", "src/textures", "../../vendor/wgpu-hal/src", "../../Cargo.lock"];

fn files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for e in std::fs::read_dir(path).unwrap() {
            files(&e.unwrap().path(), out);
        }
    } else {
        out.push(path.into());
    }
}

/// Ändert sich nur anderer Code, bleibt die Kennung gleich und ein Update übersetzt nichts neu.
fn shader_cache_id() -> u64 {
    let mut list = Vec::new();
    for source in SHADER_SOURCES {
        println!("cargo:rerun-if-changed={source}");
        files(Path::new(source), &mut list);
    }
    list.sort();
    let mut hash = DefaultHasher::new();
    for file in list {
        let bytes = std::fs::read(&file).unwrap();
        hash.write(file.to_string_lossy().replace('\\', "/").as_bytes());
        hash.write_usize(bytes.len());
        hash.write(&bytes);
    }
    hash.finish()
}

fn main() {
    println!("cargo:rustc-env=SHADER_CACHE_ID={:016x}", shader_cache_id());
    println!("cargo:rerun-if-changed=assets/icon/betterGE.rc");
    println!("cargo:rerun-if-changed=assets/icon/betterGE.ico");
    embed_resource::compile("assets/icon/betterGE.rc", embed_resource::NONE).manifest_optional().unwrap();
}
