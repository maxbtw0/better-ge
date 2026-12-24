//! Native collision cooking on save: adds missing `tm` / `cm` attachments to collision shapes.
//!
//! Which attachment a shape needs follows from the scene nodes that use it [V mapUS: 847/847 attachments]:
//! - `static="true"` without `trigger` → `tm` (triangle mesh),
//! - `dynamic`/`kinematic`, or a static trigger → `cm` (convex hull),
//! - `compoundChild="true"` without own type → type of the nearest ancestor with a rigid body type,
//!   static if there is none (also with `collision="false"`).
//!
//! A shape used by several nodes gets every attachment one of them needs, `tm` before `cm` (as GE writes it).
//! Existing attachments are kept; only missing ones are cooked (GE would otherwise cook them on load with the
//! warning "Mesh Cooking" and write them on its next save).

use crate::attributes::{rigid_body_of, RigidBody};
use std::collections::HashMap;

use i3dxml::{Document, NodeId};
use rayon::prelude::*;
use shapes::{Attachment, Entity, MeshTrailer, ShapesFile};

pub const ATTACHMENT_TM: u32 = 1;
pub const ATTACHMENT_CM: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollisionNeed {
    pub triangle_mesh: bool,
    pub convex_hull: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CookStats {
    pub triangle_meshes: usize,
    pub convex_hulls: usize,
}

impl CookStats {
    pub fn total(&self) -> usize {
        self.triangle_meshes + self.convex_hulls
    }
}

/// A `<Shape>` node that takes part in the physics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollisionNode {
    pub node: NodeId,
    pub shape_id: u32,
    /// Effective type (compound children inherit it), never `None`.
    pub body: RigidBody,
    pub trigger: bool,
}

impl CollisionNode {
    /// GE uses a convex hull (`cm`) instead of the triangle mesh (`tm`).
    pub fn convex(&self) -> bool {
        self.body != RigidBody::Static || self.trigger
    }
}

/// All collision shapes below `scene`, in document order.
pub fn collision_nodes(doc: &Document, scene: Option<NodeId>) -> Vec<CollisionNode> {
    let mut out = Vec::new();
    let Some(scene) = scene else { return out };
    let mut stack: Vec<(NodeId, Option<RigidBody>)> = doc.children(scene).map(|c| (c, None)).collect();
    stack.reverse();
    while let Some((n, ancestor)) = stack.pop() {
        let own = Some(rigid_body_of(doc, n)).filter(|r| *r != RigidBody::None);
        let compound_child = doc.get_raw(n, "compoundChild") == Some("true");
        let eff = own.or(if compound_child { Some(ancestor.unwrap_or(RigidBody::Static)) } else { None });
        if doc.tag(n) == "Shape" {
            if let (Some(body), Some(shape_id)) = (eff, doc.get_raw(n, "shapeId").and_then(|v| v.trim().parse::<u32>().ok())) {
                out.push(CollisionNode { node: n, shape_id, body, trigger: doc.get_raw(n, "trigger") == Some("true") });
            }
        }
        let next = own.or(ancestor);
        let kids: Vec<NodeId> = doc.children(n).collect();
        for c in kids.into_iter().rev() {
            stack.push((c, next));
        }
    }
    out
}

/// Required attachments per shapeId, derived from all `<Shape>` nodes below `scene`.
pub fn required_collisions(doc: &Document, scene: Option<NodeId>) -> HashMap<u32, CollisionNeed> {
    let mut out: HashMap<u32, CollisionNeed> = HashMap::new();
    for c in collision_nodes(doc, scene) {
        let need = out.entry(c.shape_id).or_default();
        if c.convex() {
            need.convex_hull = true;
        } else {
            need.triangle_mesh = true;
        }
    }
    out
}

/// Collision geometry for display, in shape space.
#[derive(Clone, Debug, Default)]
pub struct CollisionWire {
    /// Unique edges.
    pub edges: Vec<[[f32; 3]; 2]>,
    /// Center of mass (convex hulls with volume only).
    pub center_of_mass: Option<[f32; 3]>,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Edges of the triangle mesh or of the convex hull GE collides with.
pub fn collision_wire(mesh: &shapes::Mesh, convex: bool) -> CollisionWire {
    let mut out = CollisionWire::default();
    if mesh.positions.is_empty() {
        return out;
    }
    let mut seen = std::collections::HashSet::new();
    // Vertices split for normals or UVs share their position, so compare positions. `+ 0.0` turns -0 into 0.
    let mut add = |a: [f32; 3], b: [f32; 3]| {
        let (ka, kb) = (a.map(|v| (v + 0.0).to_bits()), b.map(|v| (v + 0.0).to_bits()));
        if ka != kb && seen.insert(if ka < kb { (ka, kb) } else { (kb, ka) }) {
            out.edges.push([a, b]);
        }
    };
    if convex {
        let hull = collision::hull::compute(&mesh.positions, 0.0, 0.0);
        for e in 0..hull.edges.len() {
            add(hull.vertices[hull.edge_source(e)], hull.vertices[hull.edges[e].target_vertex as usize]);
        }
        let cooked = collision::cm::cook(&mesh.positions);
        out.center_of_mass = (cooked.volume > 0.0 && cooked.center_of_mass.iter().all(|v| v.is_finite())).then_some(cooked.center_of_mass);
    } else {
        for t in mesh.absolute_indices().chunks_exact(3) {
            let p = [t[0], t[1], t[2]].map(|i| mesh.positions.get(i as usize).copied());
            if let [Some(a), Some(b), Some(c)] = p {
                add(a, b);
                add(b, c);
                add(c, a);
            }
        }
    }
    (out.min, out.max) = mesh.positions.iter().fold((mesh.positions[0], mesh.positions[0]), |(mut lo, mut hi), p| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
        (lo, hi)
    });
    out
}

/// Cooks every required but missing attachment. Returns what was added.
pub fn cook_missing(doc: &Document, scene: Option<NodeId>, shapes: &mut ShapesFile) -> CookStats {
    let needs = required_collisions(doc, scene);
    let cooked = shapes.entities.par_iter_mut().map(|e| {
        let mut stats = CookStats::default();
        let Entity::Mesh(mesh) = e else { return stats };
        if mesh.kind != shapes::MeshKind::Shape {
            return stats;
        }
        let Some(need) = needs.get(&mesh.id) else { return stats };
        let has = |m: &shapes::Mesh, f: u32| m.attachments().iter().any(|a| a.flags == f);
        let want_tm = need.triangle_mesh && !has(mesh, ATTACHMENT_TM);
        let want_cm = need.convex_hull && !has(mesh, ATTACHMENT_CM);
        if !want_tm && !want_cm {
            return stats;
        }
        let indices = mesh.absolute_indices().into_owned();
        let mut atts = match std::mem::replace(&mut mesh.trailer, MeshTrailer::None) {
            MeshTrailer::Attachments(a) => a,
            _ => Vec::new(),
        };
        if want_tm {
            let data = collision::cook_triangle_mesh(&mesh.positions, &indices);
            let pos = atts.iter().position(|a| a.flags > ATTACHMENT_TM).unwrap_or(atts.len());
            atts.insert(pos, Attachment { flags: ATTACHMENT_TM, floats: None, data });
            stats.triangle_meshes += 1;
        }
        if want_cm {
            let data = collision::cook_convex_hull(&mesh.positions);
            let pos = atts.iter().position(|a| a.flags > ATTACHMENT_CM).unwrap_or(atts.len());
            atts.insert(pos, Attachment { flags: ATTACHMENT_CM, floats: None, data });
            stats.convex_hulls += 1;
        }
        mesh.trailer = MeshTrailer::Attachments(atts);
        stats
    });
    cooked.reduce(CookStats::default, |a, b| CookStats {
        triangle_meshes: a.triangle_meshes + b.triangle_meshes,
        convex_hulls: a.convex_hulls + b.convex_hulls,
    })
}
