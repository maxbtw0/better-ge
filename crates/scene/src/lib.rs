//! scene – the editor's document model.
//!
//! The lossless i3d ([`i3dxml::Document`]) is the source of truth: commands edit its attributes/elements
//! directly; the scenegraph (pre-order node list, local/world matrices, effective visibility), the file
//! and material tables are derived from it and updated incrementally.
//!
//! ```no_run
//! use scene::{Command, ExtractOptions, MapDocument};
//! let mut map = MapDocument::open("mapUS.i3d")?;
//! let shapes = map.render_instances(&ExtractOptions::default());
//! let groups = scene::group_by_shape(&shapes); // shapeId -> instance indices
//! let node = map.find_by_name("sun").unwrap();
//! map.execute(Command::Rename { node, name: "sun2".into() })?;
//! let changes = map.take_changes(); // for UI/renderer
//! map.undo();
//! map.save_with("D:/work/mapUS.i3d", &scene::SaveOptions { persp: Some((glam::Vec3::ZERO, glam::Vec3::ZERO)), ..Default::default() })?;
//! # let _ = (groups, changes);
//! # Ok::<(), scene::SceneError>(())
//! ```
//!
//! Design for bindings: no lifetimes in public core types, everything addressed by [`NodeId`]
//! (`NodeId::index()` / `NodeId::from_index()` for plain integers), commands are plain data.

#[macro_use]
extern crate i18n;

pub mod animation;
pub mod asset_catalog;
pub mod asset_files;
pub mod attribute_transfer;
pub mod attributes;
pub mod collision;
pub mod cooking;
mod clipboard;
mod command;
mod document;
mod graph;
pub mod ground_probe;
mod history;
pub mod math;
pub mod paths;
mod render;
mod selection;
mod tables;
mod material_edit;
pub mod freeze;
mod material_maps;
pub mod map_check;
pub mod map_upgrade;
pub mod map_placeables;
pub mod material_replace;
pub mod mesh_info;
pub mod navmesh;
mod terrain_layers;
pub mod ground_textures;
mod foliage_layers;
pub mod foliage_edit;
pub mod environment;
pub mod fields;
pub mod icon;
pub mod insert;
pub mod new_mod;
pub mod mod_data;
pub mod xml_files;
mod planes;
pub mod spline;
pub mod spline_surface;
pub mod spline_tools;
pub mod terrain_edit;
pub mod brush;
pub mod placeable;
pub mod procedural;
pub mod river;
pub mod roads;

pub use animation::ClipBinding;
pub use attributes::{Combined, FieldKind, FieldSpec, FieldValue, RigidBody, Tab, UserAttr, UserAttrEdit};
pub use clipboard::SceneClipboard;
pub use command::{ChangeSet, Command, CommandOutput};
mod program;
pub use program::version;
pub use document::{write_atomic, PreviewOwner, ReplaceKeep, LoadTimings, MapDocument, NewNode, NewParent, OpenOptions, PlacedCopies, SaveOptions, SaveReport};
pub use graph::{NodeKind, NODE_TAGS};
pub use i3dxml::NodeId;
pub use material_maps::{texture_commands, CompletedMap};
pub use math::Transform;
pub use paths::PathConfig;
pub use render::{group_by_shape, ExtractOptions, LocalLight, RenderInstance, SceneLights, SunLight};
pub use selection::Selection;
pub use tables::{CustomMap, FileEntry, InstanceParameter, Material, MaterialTexture, MATERIAL_SLOT_ORDER};
pub use terrain_layers::{join_layer_attributes, split_layer_attributes, LayerAttributeDef, LayerAttributeKind, CombinedLayer, CombinedOverlayLayer, DisplacementLayerDef, DistanceTexture, GroundDetailDef, OverlayLayer, TerrainLayer, TerrainLayers, DEFAULT_GROUND_CHANNELS};
pub use foliage_layers::{max_types, FoliageMultiLayer, FoliageSystem, FoliageTypeRef};
pub use fields::{Field, FieldPoint, FieldSet};
pub use insert::{InsertKind, Primitive};
pub use placeable::{PlaceableXml, XmlSource};
pub use planes::{PlaneDef, PlaneGroup, PlaneImage, PlaneKind};

/// Re-exports for consumers (math types in the API).
pub use glam;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: {source}")]
    Parse { path: PathBuf, source: i3dxml::ParseError },
    #[error("{path}: {source}")]
    Shapes { path: PathBuf, source: shapes::Error },
    #[error("{}", t!("Edit failed: {}", .0))]
    Edit(#[from] i3dxml::EditError),
    /// Refused to write into the basegame (or another protected directory).
    #[error("{}", t!("refusing to write into protected directory: {}", .0.display()))]
    ProtectedPath(PathBuf),
    #[error("invalid node id {0:?}")]
    InvalidNode(NodeId),
    #[error("{0:?} is not a scene node")]
    NotASceneNode(NodeId),
    #[error("{0}")]
    Invalid(String),
}
