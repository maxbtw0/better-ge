//! Das Blender-Add-on `better_ge_bridge` ist in die EXE eingebettet und wird vor jedem Start in einen
//! versionierten Ordner geschrieben (`<basis>/addon/<hash>/`).

use std::path::{Path, PathBuf};

use crate::BridgeError;

/// Name des Add-on-Moduls.
pub const MODULE: &str = "better_ge_bridge";

/// Dateien des Add-ons (relativ zum Modulordner).
pub const FILES: &[(&str, &str)] = &[
    ("__init__.py", include_str!("../blender_addon/better_ge_bridge/__init__.py")),
    ("package_io.py", include_str!("../blender_addon/better_ge_bridge/package_io.py")),
    ("compat.py", include_str!("../blender_addon/better_ge_bridge/compat.py")),
    ("native.py", include_str!("../blender_addon/better_ge_bridge/native.py")),
    ("curves.py", include_str!("../blender_addon/better_ge_bridge/curves.py")),
    ("build.py", include_str!("../blender_addon/better_ge_bridge/build.py")),
    ("collect.py", include_str!("../blender_addon/better_ge_bridge/collect.py")),
    ("ui.py", include_str!("../blender_addon/better_ge_bridge/ui.py")),
];

/// Startskript (`blender --python bootstrap.py -- --bge-package <ordner>`).
pub const BOOTSTRAP: &str = include_str!("../blender_addon/bootstrap.py");

/// Inhalts-Hash (FNV-1a) aller Dateien: Ordnername der Version.
pub fn hash() -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, text) in FILES.iter().chain(std::iter::once(&("bootstrap.py", BOOTSTRAP))) {
        for b in name.bytes().chain(text.bytes()) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// Schreibt das Add-on nach `base/addon/<hash>/` (falls noch nicht vorhanden) und liefert den Pfad des Startskripts.
pub fn install(base: &Path) -> Result<PathBuf, BridgeError> {
    let dir = base.join("addon").join(hash());
    let module = dir.join(MODULE);
    std::fs::create_dir_all(&module).map_err(|e| BridgeError::io(&module, e))?;
    for (name, text) in FILES {
        let p = module.join(name);
        std::fs::write(&p, text).map_err(|e| BridgeError::io(&p, e))?;
    }
    let boot = dir.join("bootstrap.py");
    std::fs::write(&boot, BOOTSTRAP).map_err(|e| BridgeError::io(&boot, e))?;
    Ok(boot)
}
