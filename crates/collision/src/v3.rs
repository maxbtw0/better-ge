//! Minimal single-precision vector math with Bullet's `btVector3` evaluation order (scalar path).

pub type V3 = [f32; 3];

#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
#[inline]
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn length2(a: V3) -> f32 {
    dot(a, a)
}
/// `btVector3::normalize()` (scalar path: `*this /= length()`, i.e. multiply by `1 / length`).
#[inline]
pub fn normalize(a: V3) -> V3 {
    scale(a, 1.0 / length2(a).sqrt())
}
#[inline]
pub fn vmin(a: V3, b: V3) -> V3 {
    // btVector3::setMin: btSetMin(x, other.x) = if other < x { x = other }
    [if b[0] < a[0] { b[0] } else { a[0] }, if b[1] < a[1] { b[1] } else { a[1] }, if b[2] < a[2] { b[2] } else { a[2] }]
}
#[inline]
pub fn vmax(a: V3, b: V3) -> V3 {
    [if a[0] < b[0] { b[0] } else { a[0] }, if a[1] < b[1] { b[1] } else { a[1] }, if a[2] < b[2] { b[2] } else { a[2] }]
}
/// `btVector3::maxAxis`.
#[inline]
pub fn max_axis(v: V3) -> usize {
    if v[0] < v[1] {
        if v[1] < v[2] {
            2
        } else {
            1
        }
    } else if v[0] < v[2] {
        2
    } else {
        0
    }
}
