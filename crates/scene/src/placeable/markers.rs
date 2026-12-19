//! FS25-Trigger-Marker: schwebende Symbole über Triggern.
//!
//! ```xml
//! <triggerMarkers>
//!     <triggerMarker node="markerMilk" filename="$data/shared/assets/marker/markerIconMilk.i3d" />
//! </triggerMarkers>
//! ```
//! Die Marker-i3ds liegen im Basegame unter `$data/shared/assets/marker/`: eine Transform Group mit einem Quad
//! (`translation="0 1 0"`, Ausschnitt aus `markerIcons_diffuse`, glowShader `additive_billboard_pulsating`) und
//! einem kleinen Punktlicht.

use i3dxml::{Document, NodeId as XmlId};

use super::PlaceableXml;
use crate::{MapDocument, NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Marker-Symbole des Basegames (Name in `markerIcon<Name>.i3d`).
pub const MARKER_ICONS: &[&str] = &[
    "Animals", "Bales", "ExclamationMark", "Food", "Load", "Milk", "Pallet", "QuestionMark", "Shopping", "Sleep", "Slurry",
    "Train", "Unload", "Wardrobe", "Water", "Wrench",
];

/// Pfad der Marker-i3d eines Basegame-Symbols.
pub fn marker_file(icon: &str) -> String {
    format!("$data/shared/assets/marker/markerIcon{icon}.i3d")
}

/// Symbolname aus dem Dateinamen (`…/markerIconMilk.i3d` → `Milk`); sonst der Dateiname ohne Endung.
pub fn icon_name(filename: &str) -> String {
    let stem = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = stem.strip_suffix(".i3d").unwrap_or(stem);
    stem.strip_prefix("markerIcon").unwrap_or(stem).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub el: XmlId,
    /// Verweis in der XML (Mapping-ID).
    pub node: String,
    pub filename: String,
}

fn section(doc: &Document) -> Option<XmlId> {
    doc.find(doc.root(), "triggerMarkers")
}

/// Alle Marker der XML.
pub fn markers(doc: &Document) -> Vec<Marker> {
    let Some(s) = section(doc) else { return Vec::new() };
    doc.children(s)
        .filter(|&c| doc.tag(c) == "triggerMarker")
        .map(|el| Marker {
            el,
            node: doc.get(el, "node").map(|s| s.into_owned()).unwrap_or_default(),
            filename: doc.get(el, "filename").map(|s| s.into_owned()).unwrap_or_default(),
        })
        .collect()
}

impl PlaceableXml {
    /// Marker für einen Node setzen: vorhandenen Eintrag umstellen, sonst neu anlegen.
    pub fn set_marker(&mut self, map: &MapDocument, node: NodeId, filename: &str) -> Result<XmlId> {
        let existing = markers(&self.doc).into_iter().find(|m| self.node(map, &m.node) == Some(node));
        if let Some(m) = existing {
            self.doc.set(m.el, "filename", filename);
            return Ok(m.el);
        }
        let id = self.ensure_mapping(map, node)?;
        let s = self.section(&["triggerMarkers"])?;
        let el = self.doc.create_element_with("triggerMarker", &[("node", &id), ("filename", filename)]);
        self.doc.append_child(s, el)?;
        Ok(el)
    }

    /// Symbol eines vorhandenen Eintrags ändern.
    pub fn set_marker_file(&mut self, el: XmlId, filename: &str) -> Result<()> {
        self.set_attr(el, "filename", Some(filename))
    }

    /// Eintrag entfernen; ein leerer `<triggerMarkers>`-Abschnitt verschwindet mit.
    pub fn remove_marker(&mut self, el: XmlId) -> Result<()> {
        let parent = self.doc.parent(el);
        self.remove(el)?;
        if let Some(p) = parent.filter(|&p| self.doc.tag(p) == "triggerMarkers" && self.doc.children(p).next().is_none()) {
            self.remove(p)?;
        }
        Ok(())
    }
}
