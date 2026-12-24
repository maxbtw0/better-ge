//! i3dxml – lossless reader/writer for GIANTS Engine `.i3d` (XML) files.
//!
//! Port of `research/i3dxml/` (see `docs/format/i3d-xml.md`):
//! - [`Document`]: lossless arena tree (parse -> [`Document::write`] is byte-identical), with an edit API
//!   (attributes, insert/detach/remove/move). Untouched parts stay byte-identical; edited and new parts
//!   follow GE's canonical format.
//! - [`canonical::write`]: GE-10 canonical writer (regenerates the whole layout).
//! - [`attr_order`]: GE's attribute order per tag.
//!
//! Encoding is iso-8859-1 (bytes <-> chars 1:1); use [`Document::from_bytes`] / [`Document::to_bytes`].
//!
//! ```
//! let mut doc = i3dxml::Document::parse("<i3D>\n  <Scene>\n    <Shape name=\"a\" shapeId=\"1\"/>\n  </Scene>\n</i3D>").unwrap();
//! let shape = doc.iter_tag("Shape").next().unwrap();
//! doc.set(shape, "translation", "1 2 3"); // lands between name and shapeId (GE order)
//! assert!(doc.write().contains("<Shape name=\"a\" translation=\"1 2 3\" shapeId=\"1\"/>"));
//! ```

pub mod attr_order;
pub mod canonical;
mod content;
mod doc;
pub mod escape;
mod ids;
pub mod latin1;

pub use doc::{Encoding, Descendants, Document, EditError, NodeId, ParseError, RawNode};
pub use escape::{escape, unescape};
pub use ids::{fmt_id_list, id_list, map_id_list, replace_ids};
