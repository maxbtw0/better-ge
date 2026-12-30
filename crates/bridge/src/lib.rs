//! Blender-Brücke für Better GE.
//!
//! - [`export::export`]: Teilbäume einer Map → Austauschpaket (`manifest.json` + Mesh-Puffer) + [`Session`].
//! - [`blender`]: neueste installierte Blender-Version finden und mit dem Add-on starten.
//! - [`apply::read_return`] / [`apply::plan`] / [`apply::apply`]: Rückpaket aus Blender mit der Baseline
//!   vergleichen und nur das Geänderte als **ein** Undo-Schritt übernehmen ([`merge`] für Meshes).
//!
//! Format und Ablauf: `docs/format/blender-bridge.md`.

#[macro_use]
extern crate i18n;

pub mod addon;
pub mod apply;
pub mod blender;
pub mod display;
pub mod export;
pub mod merge;
pub mod package;
pub mod session;
#[doc(hidden)]
pub mod testing;

pub use apply::{apply, plan, read_return, Applied, Deletion, Plan, PlanLine, ReturnPackage};
pub use export::{collect, export, Export};
pub use session::Session;

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{}", t!("Package: {}", .0))]
    Package(String),
    #[error("{}", t!("Nothing to export"))]
    Nothing,
    #[error("{}", t!("The I3D was changed since the comparison"))]
    Stale,
    #[error("{0}")]
    Scene(#[from] scene::SceneError),
    #[error("Blender: {0}")]
    Blender(String),
}

impl BridgeError {
    pub fn io(path: &Path, source: std::io::Error) -> BridgeError {
        BridgeError::Io { path: path.to_path_buf(), source }
    }
}
