//! Eine Blender-Sitzung: Ausgangszustand (Baseline) aller exportierten Nodes, Meshes und Materialien sowie die
//! Zuordnung der in Blender neu angelegten Objekte zu den daraus erzeugten Nodes/Shapes/Materialien.
//!
//! Rückpakete werden immer gegen die Baseline verglichen; wiederholtes Senden ist idempotent (Attribute auf den
//! Endwert, Meshes vollständig ersetzt, neu angelegte Objekte über ihre uid wiedergefunden).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use scene::{NodeId, Transform};

use crate::display::Display;
use crate::package::MaterialOut;

#[derive(Clone, Debug)]
pub struct NodeBase {
    pub uid: String,
    pub node: NodeId,
    pub tag: String,
    pub name: String,
    /// uid des Eltern-Nodes (auch Proxy-uids), `None` = Szene.
    pub parent: Option<String>,
    pub transform: Transform,
    /// Rohattribute beim Export (ohne Struktur-Attribute).
    pub attrs: Vec<(String, String)>,
    pub mesh: Option<String>,
    pub curve: Option<String>,
    pub shape_id: Option<u32>,
    pub materials: Vec<u32>,
    /// Benutzerattribute (Name, Typ, Wert).
    pub user_attrs: Vec<(String, String, String)>,
}

#[derive(Clone, Debug)]
pub struct MeshBase {
    pub uid: String,
    pub shape_id: u32,
    pub mesh: shapes::Mesh,
    pub display: Display,
    /// `skinBindNodeIds` des Besitzer-Nodes, aufgelöst.
    pub bones: Vec<Option<NodeId>>,
    /// Node, dessen `materialIds`/`skinBindNodeIds` exportiert wurden.
    pub owner: NodeId,
}

#[derive(Clone, Debug, Default)]
pub struct Session {
    pub id: String,
    pub dir: PathBuf,
    pub map_path: Option<PathBuf>,
    pub nodes: Vec<NodeBase>,
    pub node_index: HashMap<String, usize>,
    /// Node → Platz in `nodes`.
    pub node_pos: HashMap<NodeId, usize>,
    /// Proxy-uid → Node.
    pub proxies: HashMap<String, NodeId>,
    pub meshes: HashMap<String, MeshBase>,
    /// Spline-uid → Entity beim Export.
    pub curves: HashMap<String, shapes::Spline>,
    /// Material-uid → Zustand beim Export (alle Materialien der Map).
    pub materials: HashMap<String, MaterialOut>,
    pub created_nodes: HashMap<String, NodeId>,
    /// Mesh- und Spline-uid → shapeId.
    pub created_meshes: HashMap<String, u32>,
    pub created_materials: HashMap<String, u32>,
    /// Schon einmal aus Blender übernommene Werte (uid → Felder). Sie werden auch dann verglichen, wenn Blender wieder
    /// den Exportstand schickt (in Blender rückgängig gemacht).
    pub applied: HashMap<String, HashSet<String>>,
    /// Zuletzt verarbeitetes Rückpaket.
    pub last_seq: u64,
}

impl Session {
    pub fn node(&self, uid: &str) -> Option<&NodeBase> {
        self.node_index.get(uid).map(|&i| &self.nodes[i])
    }

    /// Exportstand eines Nodes der Map.
    pub fn base_of(&self, n: NodeId) -> Option<&NodeBase> {
        self.node_pos.get(&n).map(|&i| &self.nodes[i])
    }

    /// Ordner der Rückpakete.
    pub fn return_dir(&self) -> PathBuf {
        self.dir.join("return")
    }

    /// Neuestes vollständiges Rückpaket (`return/<seq>/done`) nach `last_seq`.
    pub fn pending_return(&self) -> Option<(u64, PathBuf)> {
        let rd = std::fs::read_dir(self.return_dir()).ok()?;
        rd.filter_map(|e| {
            let e = e.ok()?;
            let seq: u64 = e.file_name().to_str()?.parse().ok()?;
            (seq > self.last_seq && e.path().join("done").is_file()).then(|| (seq, e.path()))
        })
        .max_by_key(|(s, _)| *s)
    }
}
