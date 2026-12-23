//! Abgetastete Straßenachse in der x/z-Ebene mit Bogenlänge.

use glam::{Vec2, Vec3};
use shapes::SplineKind;

use crate::spline::Curve;

/// Achse als Polylinie. `s` = waagerechte Bogenlänge, `t` = Spline-Parameter in Edit Points.
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub p: Vec<Vec2>,
    pub y: Vec<f32>,
    pub s: Vec<f32>,
    pub t: Vec<f32>,
    pub dir: Vec<Vec2>,
    pub closed: bool,
}

/// Rechts der Fahrtrichtung `d` (x/z, Y zeigt nach oben).
pub fn right(d: Vec2) -> Vec2 {
    Vec2::new(-d.y, d.x)
}

const STEP: f32 = 0.75;

impl Path {
    /// `None` bei weniger als zwei verschiedenen Punkten.
    pub fn new(kind: SplineKind, closed: bool, cvs: &[Vec3]) -> Option<Path> {
        let curve = Curve::new(kind, closed, cvs);
        let mut pts = Vec::new();
        for seg in 0..curve.segments() {
            let chord: f32 = (0..8).map(|k| curve.eval(seg, k as f32 / 8.0).distance(curve.eval(seg, (k + 1) as f32 / 8.0))).sum();
            let n = ((chord / STEP).ceil() as usize).clamp(2, 4000);
            pts.extend((0..n).map(|k| (curve.eval(seg, k as f32 / n as f32), seg as f32 + k as f32 / n as f32)));
        }
        let last = curve.segments().checked_sub(1)?;
        pts.push((curve.eval(last, 1.0), last as f32 + 1.0));
        Self::from_points(pts, closed)
    }

    pub fn from_points(pts: Vec<(Vec3, f32)>, closed: bool) -> Option<Path> {
        let mut out = Path { closed, ..Default::default() };
        for (q, t) in pts {
            let p = Vec2::new(q.x, q.z);
            let s = match out.p.last() {
                Some(l) if l.distance(p) < 1e-3 => continue,
                Some(l) => out.s.last().unwrap() + l.distance(p),
                None => 0.0,
            };
            out.p.push(p);
            out.y.push(q.y);
            out.s.push(s);
            out.t.push(t);
        }
        let n = out.p.len();
        if n < 2 {
            return None;
        }
        out.dir = (0..n)
            .map(|i| {
                let wrap = closed && (i == 0 || i == n - 1);
                let (a, b) = if wrap { (out.p[n - 2], out.p[1]) } else { (out.p[i.saturating_sub(1)], out.p[(i + 1).min(n - 1)]) };
                (b - a).normalize_or(Vec2::X)
            })
            .collect();
        Some(out)
    }

    /// Gerade bis `p` am Anfang oder Ende anhängen. Der Spline-Parameter bleibt dort stehen.
    pub(crate) fn extend_to(&mut self, p: Vec2, at_start: bool) {
        let mut pts: Vec<(Vec3, f32)> = self.p.iter().zip(&self.y).zip(&self.t).map(|((p, &y), &t)| (Vec3::new(p.x, y, p.y), t)).collect();
        let (at, from) = if at_start { (0, pts[0]) } else { (pts.len(), pts[pts.len() - 1]) };
        pts.insert(at, (Vec3::new(p.x, from.0.y, p.y), from.1));
        if let Some(path) = Self::from_points(pts, self.closed) {
            *self = path;
        }
    }

    pub fn len(&self) -> f32 {
        self.s.last().copied().unwrap_or(0.0)
    }

    pub fn is_empty(&self) -> bool {
        self.p.len() < 2
    }

    fn locate(values: &[f32], v: f32) -> (usize, f32) {
        let i = values.partition_point(|&x| x <= v).clamp(1, values.len() - 1) - 1;
        let d = values[i + 1] - values[i];
        (i, if d > 0.0 { ((v - values[i]) / d).clamp(0.0, 1.0) } else { 0.0 })
    }

    /// Segment und Anteil zur Bogenlänge.
    pub fn segment(&self, s: f32) -> (usize, f32) {
        Self::locate(&self.s, s)
    }

    /// Achspunkt und Richtung bei `s` (an den Enden festgehalten).
    pub fn at(&self, s: f32) -> (Vec2, Vec2) {
        let (i, f) = self.segment(s);
        (self.p[i].lerp(self.p[i + 1], f), self.dir[i].lerp(self.dir[i + 1], f).normalize_or(self.dir[i]))
    }

    pub fn height(&self, s: f32) -> f32 {
        let (i, f) = self.segment(s);
        self.y[i] + (self.y[i + 1] - self.y[i]) * f
    }

    /// Bogenlänge zum Spline-Parameter.
    pub fn s_at(&self, t: f32) -> f32 {
        let (i, f) = Self::locate(&self.t, t);
        self.s[i] + (self.s[i + 1] - self.s[i]) * f
    }

    /// Spline-Parameter zur Bogenlänge.
    pub fn t_at(&self, s: f32) -> f32 {
        let (i, f) = self.segment(s);
        self.t[i] + (self.t[i + 1] - self.t[i]) * f
    }

    /// Nächster Achspunkt: (Bogenlänge, Abstand).
    pub fn project(&self, q: Vec2) -> (f32, f32) {
        let mut best = (0.0, f32::MAX);
        for i in 0..self.p.len() - 1 {
            let (a, d) = (self.p[i], self.p[i + 1] - self.p[i]);
            let f = ((q - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
            let dist = (a + d * f).distance_squared(q);
            if dist < best.1 {
                best = (self.s[i] + (self.s[i + 1] - self.s[i]) * f, dist);
            }
        }
        (best.0, best.1.sqrt())
    }

    pub fn bounds(&self) -> (Vec2, Vec2) {
        self.p.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &p| (lo.min(p), hi.max(p)))
    }

    /// Kleinster Krümmungsradius im Umkreis von `span` m um `s`.
    pub fn radius(&self, s: f32, span: f32) -> f32 {
        let (a, b) = (self.at(s - span).1, self.at(s + span).1);
        let angle = a.angle_to(b).abs();
        let length = (s + span).min(self.len()) - (s - span).max(0.0);
        if angle < 1e-4 { f32::MAX } else { length / angle }
    }

    /// Schnittpunkte zweier Achsen: Bogenlängen auf beiden.
    pub fn crossings(&self, other: &Path) -> Vec<(f32, f32)> {
        const BLOCK: usize = 16;
        let blocks = |p: &Path| -> Vec<(usize, usize, Vec2, Vec2)> {
            (0..p.p.len() - 1)
                .step_by(BLOCK)
                .map(|a| {
                    let b = (a + BLOCK).min(p.p.len() - 1);
                    let (lo, hi) = p.p[a..=b].iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &q| (lo.min(q), hi.max(q)));
                    (a, b, lo, hi)
                })
                .collect()
        };
        let (left, right) = (blocks(self), blocks(other));
        let mut out = Vec::new();
        for &(a0, a1, alo, ahi) in &left {
            for &(b0, b1, blo, bhi) in &right {
                if alo.cmpgt(bhi).any() || blo.cmpgt(ahi).any() {
                    continue;
                }
                for i in a0..a1 {
                    for j in b0..b1 {
                        let (p, r) = (self.p[i], self.p[i + 1] - self.p[i]);
                        let (q, u) = (other.p[j], other.p[j + 1] - other.p[j]);
                        let det = r.perp_dot(u);
                        if det.abs() < 1e-9 {
                            continue;
                        }
                        let (f, g) = ((q - p).perp_dot(u) / det, (q - p).perp_dot(r) / det);
                        if (0.0..=1.0).contains(&f) && (0.0..=1.0).contains(&g) {
                            out.push((self.s[i] + r.length() * f, other.s[j] + u.length() * g));
                        }
                    }
                }
            }
        }
        out
    }
}
