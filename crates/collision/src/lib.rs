//! Native collision cooking for GIANTS Engine shapes (FS25), reproducing what GE writes into
//! `.i3d.shapes` attachments:
//! - [`cook_triangle_mesh`] → `tm` v3 (static collisions: welded mesh, Bullet quantized BVH, internal edge info),
//! - [`cook_convex_hull`] → `cm` v4 (dynamic rigid bodies: shrunk convex hull, volume, center of mass, inertia).
//!
//! GE builds both with Bullet Physics; the relevant parts are ported here in single precision
//! (Bullet: zlib license, see `LICENSE-bullet.txt`). Format: `docs/format/collision.md`.

pub mod bvh;
pub mod cm;
pub mod edge;
pub mod hull;
mod msvc_sort;
pub mod simplify;
pub mod tm;
mod v3;
pub mod weld;

pub use v3::V3;

/// `BT_LARGE_FLOAT` (single precision build).
pub const BT_LARGE_FLOAT: f32 = 1e18;

/// Cooks a `tm` v3 attachment payload (attachment flags = 1) from shape-local positions and a triangle list.
pub fn cook_triangle_mesh(positions: &[[f32; 3]], indices: &[u32]) -> Vec<u8> {
    tm::cook(positions, indices).to_bytes()
}

/// Cooks a `cm` v4 attachment payload (attachment flags = 2) from shape-local positions.
pub fn cook_convex_hull(positions: &[[f32; 3]]) -> Vec<u8> {
    cm::cook(positions).to_bytes()
}
