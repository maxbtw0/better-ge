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

use std::collections::HashMap;

use i3dxml::{Document, NodeId};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rb {
    Static,
    Dynamic,
    Kinematic,
}

fn rb_type(doc: &Document, n: NodeId) -> Option<Rb> {
    let t = |k: &str| doc.get_raw(n, k) == Some("true");
    if t("static") {
        Some(Rb::Static)
    } else if t("dynamic") {
        Some(Rb::Dynamic)
    } else if t("kinematic") {
        Some(Rb::Kinematic)
    } else {
        None
    }
}

/// Required attachments per shapeId, derived from all `<Shape>` nodes below `scene`.
pub fn required_collisions(doc: &Document, scene: Option<NodeId>) -> HashMap<u32, CollisionNeed> {
    let mut out: HashMap<u32, CollisionNeed> = HashMap::new();
    let Some(scene) = scene else { return out };
    let mut stack: Vec<(NodeId, Option<Rb>)> = doc.children(scene).map(|c| (c, None)).collect();
    stack.reverse();
    while let Some((n, ancestor)) = stack.pop() {
        let own = rb_type(doc, n);
        let compound_child = doc.get_raw(n, "compoundChild") == Some("true");
        let eff = own.or(if compound_child { Some(ancestor.unwrap_or(Rb::Static)) } else { None });
        if doc.tag(n) == "Shape" {
            if let (Some(eff), Some(id)) = (eff, doc.get_raw(n, "shapeId").and_then(|v| v.trim().parse::<u32>().ok())) {
                let trigger = doc.get_raw(n, "trigger") == Some("true");
                let need = out.entry(id).or_default();
                if eff == Rb::Static && !trigger {
                    need.triangle_mesh = true;
                } else {
                    need.convex_hull = true;
                }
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

/// Cooks every required but missing attachment. Returns what was added.
pub fn cook_missing(doc: &Document, scene: Option<NodeId>, shapes: &mut ShapesFile) -> CookStats {
    let needs = required_collisions(doc, scene);
    let mut stats = CookStats::default();
    for e in &mut shapes.entities {
        let Entity::Mesh(mesh) = e else { continue };
        if mesh.kind != shapes::MeshKind::Shape {
            continue;
        }
        let Some(need) = needs.get(&mesh.id) else { continue };
        let has = |m: &shapes::Mesh, f: u32| m.attachments().iter().any(|a| a.flags == f);
        let want_tm = need.triangle_mesh && !has(mesh, ATTACHMENT_TM);
        let want_cm = need.convex_hull && !has(mesh, ATTACHMENT_CM);
        if !want_tm && !want_cm {
            continue;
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
    }
    stats
}
