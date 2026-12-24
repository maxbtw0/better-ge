//! Splines der `.i3d.shapes` (Typ 2 kubisch, Typ 6 linear): Auswertung, Edit Points, Längen, Bearbeitung.
//!
//! GE speichert pro Spline **Control Vertices** (CVs, lokal zum Shape-Node). Auf der Kurve liegt zu jedem CV
//! genau ein **Edit Point** (EP): `getSplineEP(spline, i)` läuft in den GE-Skripten über
//! `0 .. getSplineNumOfCV(spline) - 1` (`MapToolkitUtils.alignSplineToCollision`), `setSplineEP`/`setSplineCV` setzen
//! beide getrennt. [V GE-Skripte]
//!
//! Kurve – **Hypothese [H]**, gestützt durch einen GE-Screenshot (der mittlere EP liegt bei
//! (S + 4·CV + E) / 6, die Endtangenten zeigen auf den blauen CV): kubische Splines sind uniforme kubische
//! B-Splines. Offene Splines werden an den Enden mit gespiegelten Phantompunkten
//! 2·P0 − P1 bzw. 2·Pn−1 − Pn−2 ergänzt (Kurve beginnt im ersten und endet im letzten CV, Endkrümmung 0);
//! geschlossene sind periodisch. Damit gilt `EP_i = (P_{i-1} + 4·P_i + P_{i+1}) / 6`, an offenen Enden `EP = P`.
//! Lineare Splines: EP = CV. **[V] GE-Test T10** (2026-12-12): alle abgelesenen EP-Abstände stimmen; GE misst
//! Längen per Sehnenzug ([`GE_CHORDS`]).

use glam::Vec3;
use shapes::SplineKind;

/// Ausgewertete Spline: Segmentpunkte (bei kubisch inkl. Padding) und Knoten der EPs.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    kind: SplineKind,
    closed: bool,
    /// Kubisch: B-Spline-Kontrollpunktfolge (Segment s nutzt `q[s..s + 4]`); linear: Polygonpunkte.
    q: Vec<Vec3>,
    /// Knoten (Segmentgrenze) jedes EP.
    ep_knot: Vec<usize>,
}

/// Sehnen pro kubischem Segment bei der Längenmessung (wie GE, [H] 29–36 passen bei Rundung).
pub const GE_CHORDS: usize = 32;

/// Gauss-Legendre-Stützstellen/Gewichte (5 Punkte) auf [0, 1].
const GL5: [(f32, f32); 5] = [
    (0.046_910_077, 0.118_463_44),
    (0.230_765_35, 0.239_314_34),
    (0.5, 0.284_444_45),
    (0.769_234_6, 0.239_314_34),
    (0.953_089_9, 0.118_463_44),
];

impl Curve {
    pub fn new(kind: SplineKind, closed: bool, cvs: &[Vec3]) -> Curve {
        let n = cvs.len();
        let round = closed && n >= 3;
        if n == 0 {
            return Curve { kind, closed: round, q: Vec::new(), ep_knot: Vec::new() };
        }
        match kind {
            SplineKind::Linear => {
                let mut q = cvs.to_vec();
                if closed && n >= 3 {
                    q.push(cvs[0]);
                }
                Curve { kind, closed: round, q, ep_knot: (0..n).collect() }
            }
            SplineKind::Cubic if closed && n >= 3 => {
                let mut q = Vec::with_capacity(n + 3);
                q.push(cvs[n - 1]);
                q.extend_from_slice(cvs);
                q.push(cvs[0]);
                q.push(cvs[1]);
                Curve { kind, closed: round, q, ep_knot: (0..n).collect() }
            }
            SplineKind::Cubic if n == 1 => Curve { kind, closed: round, q: vec![cvs[0]], ep_knot: vec![0] },
            SplineKind::Cubic => {
                // gespiegelte Phantompunkte 2·P0 − P1 und 2·Pn−1 − Pn−2 (GE-Test T10)
                let mut q = Vec::with_capacity(n + 2);
                q.push(2.0 * cvs[0] - cvs[1]);
                q.extend_from_slice(cvs);
                q.push(2.0 * cvs[n - 1] - cvs[n - 2]);
                Curve { kind, closed: round, q, ep_knot: (0..n).collect() }
            }
        }
    }

    /// Kurve aus einer gespeicherten Spline (CVs ggf. vorher transformieren: B-Splines sind affin invariant).
    pub fn of(s: &shapes::Spline, transform: impl Fn(Vec3) -> Vec3) -> Curve {
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| transform(Vec3::from(p))).collect();
        Curve::new(s.kind, s.is_closed(), &cvs)
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn is_linear(&self) -> bool {
        self.kind == SplineKind::Linear
    }

    pub fn segments(&self) -> usize {
        match self.kind {
            SplineKind::Linear => self.q.len().saturating_sub(1),
            SplineKind::Cubic => self.q.len().saturating_sub(3),
        }
    }

    /// Punkt in Segment `seg` bei `t` ∈ [0, 1].
    pub fn eval(&self, seg: usize, t: f32) -> Vec3 {
        if self.segments() == 0 {
            return self.q.first().copied().unwrap_or(Vec3::ZERO);
        }
        let seg = seg.min(self.segments() - 1);
        match self.kind {
            SplineKind::Linear => self.q[seg].lerp(self.q[seg + 1], t),
            SplineKind::Cubic => {
                let [a, b, c, d] = [self.q[seg], self.q[seg + 1], self.q[seg + 2], self.q[seg + 3]];
                let (t2, t3) = (t * t, t * t * t);
                let s = 1.0 - t;
                (a * (s * s * s) + b * (3.0 * t3 - 6.0 * t2 + 4.0) + c * (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) + d * t3) / 6.0
            }
        }
    }

    fn derivative(&self, seg: usize, t: f32) -> Vec3 {
        match self.kind {
            SplineKind::Linear => self.q[seg + 1] - self.q[seg],
            SplineKind::Cubic => {
                let [a, b, c, d] = [self.q[seg], self.q[seg + 1], self.q[seg + 2], self.q[seg + 3]];
                let s = 1.0 - t;
                (-a * (s * s) + b * (3.0 * t * t - 4.0 * t) + c * (-3.0 * t * t + 2.0 * t + 1.0) + d * (t * t)) * 0.5
            }
        }
    }

    /// Punkt an Knoten `k` (0 ..= segments).
    pub fn knot_point(&self, k: usize) -> Vec3 {
        if k >= self.segments() { self.eval(self.segments().max(1) - 1, 1.0) } else { self.eval(k, 0.0) }
    }

    /// Knoten (Segmentgrenze) jedes EP; Polylinien-Index = Knoten · Unterteilung (linear: Knoten).
    pub fn ep_knots(&self) -> &[usize] {
        &self.ep_knot
    }

    /// Edit Points (einer pro CV, auf der Kurve).
    pub fn edit_points(&self) -> Vec<Vec3> {
        self.ep_knot.iter().map(|&k| self.knot_point(k)).collect()
    }

    /// Polylinie mit `per_segment` Abschnitten pro Segment (enthält alle Knoten; lineare Segmente
    /// werden nicht unterteilt).
    pub fn polyline(&self, per_segment: usize) -> Vec<Vec3> {
        let segs = self.segments();
        if segs == 0 {
            return self.q.first().map(|&p| vec![p]).unwrap_or_default();
        }
        let per = if self.kind == SplineKind::Linear { 1 } else { per_segment.max(1) };
        let mut out = Vec::with_capacity(segs * per + 1);
        for s in 0..segs {
            for j in 0..per {
                out.push(self.eval(s, j as f32 / per as f32));
            }
        }
        out.push(self.eval(segs - 1, 1.0));
        out
    }

    /// Segmentlänge wie im GE: Sehnenzug mit [`GE_CHORDS`] Abschnitten (GE-Test T10: exakte Bogenlänge liegt
    /// ~0,01 m darüber, 32 Sehnen treffen alle abgelesenen Werte).
    fn segment_length(&self, seg: usize) -> f32 {
        if self.kind == SplineKind::Linear {
            return self.derivative(seg, 0.0).length();
        }
        let mut len = 0.0f64;
        let mut prev = self.eval(seg, 0.0);
        for k in 1..=GE_CHORDS {
            let p = self.eval(seg, k as f32 / GE_CHORDS as f32);
            len += prev.distance(p) as f64;
            prev = p;
        }
        len as f32
    }

    /// Exakte Bogenlänge eines Segments (Gauss-Legendre).
    pub fn segment_arc_length(&self, seg: usize) -> f32 {
        if self.kind == SplineKind::Linear {
            return self.derivative(seg, 0.0).length();
        }
        const SUB: usize = 4;
        let mut len = 0.0;
        for k in 0..SUB {
            for (x, w) in GL5 {
                len += w * self.derivative(seg, (k as f32 + x) / SUB as f32).length();
            }
        }
        len / SUB as f32
    }

    /// Bogenlänge vom Anfang bis zu jedem Knoten (Länge `segments() + 1`).
    pub fn knot_lengths(&self) -> Vec<f32> {
        let mut acc = 0.0f64;
        let mut out = vec![0.0];
        for s in 0..self.segments() {
            acc += self.segment_length(s) as f64;
            out.push(acc as f32);
        }
        out
    }

    /// Bogenlänge bis zu jedem EP.
    pub fn ep_distances(&self) -> Vec<f32> {
        let l = self.knot_lengths();
        self.ep_knot.iter().map(|&k| l[k.min(l.len() - 1)]).collect()
    }

    /// Punkt und Richtung (Länge 1) an jeder Bogenlänge ab dem Anfang. Offene Splines begrenzen auf ihre Enden,
    /// geschlossene laufen rundherum weiter.
    pub fn sample(&self, distances: &[f32]) -> Vec<(Vec3, Vec3)> {
        let knots = self.knot_lengths();
        let total = *knots.last().expect("nie leer");
        let segs = self.segments();
        if segs == 0 || total <= 0.0 {
            return vec![(self.eval(0, 0.0), Vec3::ZERO); distances.len()];
        }
        let chords = if self.kind == SplineKind::Linear { 1 } else { GE_CHORDS };
        let at = |&d: &f32| {
            let d = if self.closed { d.rem_euclid(total) } else { d.clamp(0.0, total) };
            let seg = knots.partition_point(|&l| l <= d).clamp(1, segs) - 1;
            let (mut from, mut prev) = (knots[seg], self.eval(seg, 0.0));
            for k in 1..=chords {
                let next = self.eval(seg, k as f32 / chords as f32);
                let len = prev.distance(next);
                if d <= from + len || k == chords {
                    let part = if len > 0.0 { ((d - from) / len).clamp(0.0, 1.0) } else { 0.0 };
                    let t = (k as f32 - 1.0 + part) / chords as f32;
                    let dir = self.derivative(seg, t).try_normalize().unwrap_or_else(|| (next - prev).normalize_or_zero());
                    return (self.eval(seg, t), dir);
                }
                (from, prev) = (from + len, next);
            }
            unreachable!("letzte Sehne")
        };
        distances.iter().map(at).collect()
    }

    /// Nächster Kurvenpunkt zu `p` und seine Bogenlänge ab dem Anfang.
    pub fn nearest(&self, p: Vec3) -> (f32, Vec3) {
        let points = self.polyline(GE_CHORDS);
        let (mut walked, mut best) = (0.0, (0.0, points.first().copied().unwrap_or(Vec3::ZERO)));
        for w in points.windows(2) {
            let d = w[1] - w[0];
            let k = if d.length_squared() > 0.0 { ((p - w[0]).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
            let q = w[0] + d * k;
            if q.distance_squared(p) < best.1.distance_squared(p) {
                best = (walked + d.length() * k, q);
            }
            walked += d.length();
        }
        best
    }

    /// Gesamtlänge (bei geschlossenen Splines einmal rundherum).
    pub fn length(&self) -> f32 {
        self.knot_lengths().last().copied().unwrap_or(0.0)
    }
}

/// Edit Points der gespeicherten CVs.
pub fn edit_points(kind: SplineKind, closed: bool, cvs: &[Vec3]) -> Vec<Vec3> {
    Curve::new(kind, closed, cvs).edit_points()
}

/// CVs der kubischen Spline, deren Edit Points `eps` sind (Umkehrung von [`edit_points`]). Das System ist
/// diagonaldominant: der Gauss-Seidel-Fehler sinkt je Durchgang mindestens auf die Hälfte.
pub fn cvs_from_edit_points(closed: bool, eps: &[Vec3]) -> Vec<Vec3> {
    let n = eps.len();
    let periodic = closed && n >= 3;
    if n < 3 {
        return eps.to_vec();
    }
    let e: Vec<glam::DVec3> = eps.iter().map(|p| p.as_dvec3()).collect();
    let mut p = e.clone();
    for _ in 0..60 {
        for i in 0..n {
            if !periodic && (i == 0 || i == n - 1) {
                continue;
            }
            p[i] = (6.0 * e[i] - p[(i + n - 1) % n] - p[(i + 1) % n]) / 4.0;
        }
    }
    p.into_iter().map(|v| v.as_vec3()).collect()
}

/// Ergebnis von [`fit_bezier`].
#[derive(Clone, Debug, PartialEq)]
pub struct BezierFit {
    pub kind: SplineKind,
    pub cvs: Vec<Vec3>,
    /// Größte gemessene Abweichung von der Bézierkurve (m).
    pub error: f32,
}

/// Zielabweichung von [`fit_bezier`] (m).
pub const BEZIER_TOLERANCE: f32 = 0.005;

/// GIANTS-Spline zu einer Bézierkurve (je Punkt `[linker Griff, Punkt, rechter Griff]`). Nur gerade Abschnitte →
/// linear. Sonst kubisch durch die Bézierpunkte; jeder Abschnitt wird so oft unterteilt (höchstens 32×), bis die
/// Abweichung unter [`BEZIER_TOLERANCE`] liegt. Kurven, die schon GIANTS-Splines sind, kommen unverändert zurück.
pub fn fit_bezier(closed: bool, pts: &[[Vec3; 3]]) -> BezierFit {
    let n = pts.len();
    let closed = closed && n >= 3;
    let segs = if closed { n } else { n.saturating_sub(1) };
    let anchors: Vec<Vec3> = pts.iter().map(|p| p[1]).collect();
    let controls = |s: usize| {
        let (a, b) = (&pts[s], &pts[(s + 1) % n]);
        [a[1], a[2], b[0], b[1]]
    };
    let eval = |s: usize, t: f32| {
        let [a, b, c, d] = controls(s);
        let u = 1.0 - t;
        a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
    };
    // gerade: beide Griffe liegen auf der Strecke
    let straight = (0..segs).all(|s| {
        let [a, b, c, d] = controls(s);
        let len = a.distance(d);
        let dir = (d - a).normalize_or_zero();
        let tol = 1e-4 * len.max(1e-3);
        [b, c].iter().all(|&h| {
            let k = (h - a).dot(dir);
            (h - a - dir * k).length() <= tol && k >= -tol && k <= len + tol
        })
    });
    if straight {
        return BezierFit { kind: SplineKind::Linear, cvs: anchors, error: 0.0 };
    }
    // Abstand eines Punkts von der Bézierkurve in der Umgebung von (s, t): Parameter dürfen abweichen, die Form zählt
    let distance_to = |s: usize, t: f32, p: Vec3| {
        const STEP: f32 = 1.0 / 64.0;
        let at = |k: i32| {
            let x = (t + k as f32 * STEP) as f64 + s as f64;
            let x = if closed { x.rem_euclid(segs as f64) } else { x.clamp(0.0, segs as f64) };
            let i = (x as usize).min(segs - 1);
            eval(i, (x - i as f64) as f32)
        };
        (-8..8).map(|k| (at(k), at(k + 1))).fold(f32::MAX, |m, (a, b)| {
            let d = b - a;
            let k = if d.length_squared() > 0.0 { ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
            m.min(p.distance(a + d * k))
        })
    };
    let mut best: Option<BezierFit> = None;
    for per in [1usize, 2, 3, 4, 6, 8, 12, 16, 24, 32] {
        let mut eps: Vec<Vec3> = (0..segs).flat_map(|s| (0..per).map(move |k| (s, k))).map(|(s, k)| eval(s, k as f32 / per as f32)).collect();
        if !closed {
            eps.push(anchors[n - 1]);
        }
        let cvs = cvs_from_edit_points(closed, &eps);
        let curve = Curve::new(SplineKind::Cubic, closed, &cvs);
        let mut error = 0.0f32;
        for seg in 0..curve.segments() {
            for k in 1..8 {
                let t = k as f32 / 8.0;
                error = error.max(distance_to(seg / per, ((seg % per) as f32 + t) / per as f32, curve.eval(seg, t)));
            }
        }
        if best.as_ref().is_none_or(|b| error < b.error) {
            best = Some(BezierFit { kind: SplineKind::Cubic, cvs, error });
        }
        if error <= BEZIER_TOLERANCE {
            break;
        }
    }
    best.unwrap_or(BezierFit { kind: SplineKind::Cubic, cvs: anchors, error: 0.0 })
}

#[allow(clippy::needless_range_loop)]
/// Verschiebt EP `i` nach `target` und gibt die neuen CVs zurück. Alle anderen EPs bleiben (bis auf
/// < 1e-9 relativ) liegen; geändert werden nur CVs in einem Fenster von ±16 um `i` (der Einfluss klingt mit
/// (2 − √3)^k ≈ 0,27^k ab), weiter entfernte CVs bleiben bitgleich.
pub fn move_edit_point(kind: SplineKind, closed: bool, cvs: &[Vec3], i: usize, target: Vec3) -> Vec<Vec3> {
    let n = cvs.len();
    let mut out = cvs.to_vec();
    if i >= n {
        return out;
    }
    let current = edit_points(kind, closed, cvs)[i];
    let d = target - current;
    let periodic = closed && n >= 3;
    if kind == SplineKind::Linear || n < 3 {
        out[i] += d;
        return out;
    }
    const R: usize = 16;
    let idx: Vec<usize> = if periodic {
        if n <= 2 * R + 1 { (0..n).collect() } else { (0..=2 * R).map(|k| (i + n - R + k) % n).collect() }
    } else {
        (i.saturating_sub(R)..=(i + R).min(n - 1)).collect()
    };
    let m = idx.len();
    let row_of = |k: usize| idx.iter().position(|&x| x == k);
    // Lineares System A·Δ = e_i·d (pro Achse gleich): EP-Gleichungen der Fenster-CVs, Δ außerhalb = 0
    let mut a = vec![vec![0.0f64; m]; m];
    let mut b = vec![[0.0f64; 3]; m];
    for (r, &k) in idx.iter().enumerate() {
        if !periodic && (k == 0 || k == n - 1) {
            a[r][r] = 1.0;
        } else {
            a[r][r] += 4.0 / 6.0;
            for nb in [(k + n - 1) % n, (k + 1) % n] {
                if let Some(c) = row_of(nb) {
                    a[r][c] += 1.0 / 6.0;
                }
            }
        }
        if k == i {
            b[r] = [d.x as f64, d.y as f64, d.z as f64];
        }
    }
    // Gauss-Elimination mit Spaltenpivot (m ≤ 33)
    for col in 0..m {
        let piv = (col..m).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs())).unwrap();
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..m {
            let f = a[r][col] / a[col][col];
            if f != 0.0 {
                for c in col..m {
                    a[r][c] -= f * a[col][c];
                }
                for ax in 0..3 {
                    b[r][ax] -= f * b[col][ax];
                }
            }
        }
    }
    let mut x = vec![[0.0f64; 3]; m];
    for r in (0..m).rev() {
        for ax in 0..3 {
            let s: f64 = (r + 1..m).map(|c| a[r][c] * x[c][ax]).sum();
            x[r][ax] = (b[r][ax] - s) / a[r][r];
        }
    }
    for (r, &k) in idx.iter().enumerate() {
        let delta = Vec3::new(x[r][0] as f32, x[r][1] as f32, x[r][2] as f32);
        if delta.abs().max_element() > 1e-7 * (1.0 + d.length()) {
            out[k] += delta;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).abs().max_element() <= eps
    }

    #[test]
    fn open_cubic_starts_and_ends_in_the_end_cvs_and_middle_ep_is_weighted_average() {
        let cvs = [v(0.0, 0.0, 0.0), v(2.0, 0.0, 8.0), v(10.0, 0.0, 0.0)];
        let c = Curve::new(SplineKind::Cubic, false, &cvs);
        assert_eq!(c.segments(), 2);
        let ep = c.edit_points();
        assert_eq!(ep.len(), 3);
        assert!(close(ep[0], cvs[0], 1e-6));
        assert!(close(ep[2], cvs[2], 1e-6));
        assert!(close(ep[1], (cvs[0] + 4.0 * cvs[1] + cvs[2]) / 6.0, 1e-5));
        let poly = c.polyline(8);
        assert!(close(poly[0], cvs[0], 1e-6) && close(*poly.last().unwrap(), cvs[2], 1e-5));
        // Endtangenten zeigen zum mittleren CV (Richtung S → E)
        let t0 = c.derivative(0, 0.0).normalize();
        assert!(t0.dot((cvs[1] - cvs[0]).normalize()) > 0.999, "{t0}");
        let t1 = c.derivative(c.segments() - 1, 1.0).normalize();
        assert!(t1.dot((cvs[2] - cvs[1]).normalize()) > 0.999, "{t1}");
    }

    #[test]
    fn lengths_match_a_fine_polyline() {
        let cvs = [v(0.0, 0.0, 0.0), v(2.0, 0.0, 8.0), v(10.0, 0.0, 0.0)];
        let c = Curve::new(SplineKind::Cubic, false, &cvs);
        let poly = c.polyline(4000);
        let fine: f32 = poly.windows(2).map(|w| w[0].distance(w[1])).sum();
        let arc: f32 = (0..c.segments()).map(|s| c.segment_arc_length(s)).sum();
        assert!((arc - fine).abs() < 1e-3, "{arc} vs {fine}");
        assert!(c.length() <= arc && arc - c.length() < 2e-3, "Sehnenzug knapp unter der Bogenlänge");
        assert_eq!(c.ep_distances()[0], 0.0);
    }

    /// GE-Test T10 (2026-12-12): im GE abgelesene Abstände an den Edit Points.
    #[test]
    fn ep_distances_match_ge_t10() {
        let cases: [(bool, Vec<Vec3>, Vec<f32>); 3] = [
            (false, vec![v(0.0, 0.0, 0.0), v(20.0, 0.0, 80.0), v(100.0, 0.0, 0.0)], vec![0.0, 64.98]),
            (
                false,
                vec![v(0.0, 0.0, 0.0), v(10.0, 0.0, 30.0), v(30.0, 5.0, -20.0), v(50.0, 0.0, 40.0), v(80.0, 0.0, 0.0)],
                vec![0.0, 22.74, 49.75, 83.44, 122.13],
            ),
            (true, vec![v(0.0, 0.0, 0.0), v(60.0, 0.0, 0.0), v(60.0, 0.0, 40.0), v(0.0, 0.0, 40.0)], vec![0.0, 41.78, 73.66, 115.44]),
        ];
        for (closed, cvs, ge) in cases {
            let d = Curve::new(SplineKind::Cubic, closed, &cvs).ep_distances();
            let shown: Vec<f32> = d.iter().take(ge.len()).map(|x| (x * 100.0).round() / 100.0).collect();
            assert_eq!(shown, ge, "closed={closed}: {d:?}");
        }
        let lin = Curve::new(SplineKind::Linear, false, &[v(0.0, 0.0, 0.0), v(30.0, 0.0, 40.0), v(30.0, 0.0, 100.0)]);
        assert_eq!(lin.ep_distances(), vec![0.0, 50.0, 110.0]);
    }

    #[test]
    fn closed_cubic_is_periodic() {
        let cvs = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(10.0, 0.0, 10.0), v(0.0, 0.0, 10.0)];
        let c = Curve::new(SplineKind::Cubic, true, &cvs);
        assert_eq!(c.segments(), 4);
        let poly = c.polyline(4);
        assert!(close(poly[0], *poly.last().unwrap(), 1e-5), "geschlossen");
        let ep = c.edit_points();
        assert!(close(ep[0], (cvs[3] + 4.0 * cvs[0] + cvs[1]) / 6.0, 1e-5));
    }

    #[test]
    fn linear_spline_is_the_cv_polygon() {
        let cvs = [v(0.0, 0.0, 0.0), v(3.0, 0.0, 4.0), v(3.0, 0.0, 10.0)];
        let c = Curve::new(SplineKind::Linear, false, &cvs);
        assert_eq!(c.edit_points(), cvs.to_vec());
        assert_eq!(c.polyline(8), cvs.to_vec());
        assert!((c.length() - 11.0).abs() < 1e-5);
        assert!((Curve::new(SplineKind::Linear, true, &cvs).length() - (11.0 + 109f32.sqrt())).abs() < 1e-4);
    }

    /// Bézierdarstellung einer GIANTS-Spline: Punkt = EP, Griffe bei (2·P + Nachbar) / 3.
    fn as_bezier(closed: bool, cvs: &[Vec3]) -> Vec<[Vec3; 3]> {
        let n = cvs.len();
        let ep = edit_points(SplineKind::Cubic, closed, cvs);
        (0..n)
            .map(|i| {
                let left = if i == 0 && !closed { ep[0] } else { (2.0 * cvs[i] + cvs[(i + n - 1) % n]) / 3.0 };
                let right = if i == n - 1 && !closed { ep[i] } else { (2.0 * cvs[i] + cvs[(i + 1) % n]) / 3.0 };
                [left, ep[i], right]
            })
            .collect()
    }

    #[test]
    fn bezier_form_of_a_spline_gives_back_its_cvs() {
        let cvs = [v(0.0, 0.0, 0.0), v(10.0, 1.0, 30.0), v(30.0, 5.0, -20.0), v(50.0, 0.0, 40.0), v(80.0, 2.0, 0.0)];
        for closed in [false, true] {
            let fit = fit_bezier(closed, &as_bezier(closed, &cvs));
            assert_eq!((fit.kind, fit.cvs.len()), (SplineKind::Cubic, cvs.len()), "closed={closed} {}", fit.error);
            assert!(fit.cvs.iter().zip(&cvs).all(|(a, b)| close(*a, *b, 1e-4)), "{:?}", fit.cvs);
        }
    }

    #[test]
    fn free_bezier_is_subdivided_until_it_fits_and_straight_segments_become_linear() {
        // Viertelkreis-artige Griffe: keine gleichmäßige B-Spline
        let pts = [
            [v(-1.0, 0.0, 0.0), v(0.0, 0.0, 0.0), v(8.0, 0.0, 0.0)],
            [v(10.0, 0.0, 9.0), v(10.0, 0.0, 10.0), v(10.0, 0.0, 12.0)],
            [v(12.0, 0.0, 30.0), v(30.0, 0.0, 30.0), v(31.0, 0.0, 30.0)],
        ];
        let fit = fit_bezier(false, &pts);
        assert_eq!(fit.kind, SplineKind::Cubic);
        assert!(fit.error < 0.01 && fit.cvs.len() > 3, "{} {}", fit.error, fit.cvs.len());
        assert!(close(fit.cvs[0], pts[0][1], 1e-6) && close(*fit.cvs.last().unwrap(), pts[2][1], 1e-6));
        let line = |a: Vec3, b: Vec3, c: Vec3| [b.lerp(a, 1.0 / 3.0), b, b.lerp(c, 1.0 / 3.0)];
        let (a, b, c) = (v(0.0, 0.0, 0.0), v(3.0, 0.0, 0.0), v(3.0, 0.0, 6.0));
        let fit = fit_bezier(false, &[line(a, a, b), line(a, b, c), line(b, c, c)]);
        assert_eq!((fit.kind, fit.cvs), (SplineKind::Linear, vec![a, b, c]));
    }

    #[test]
    fn moving_an_edit_point_keeps_the_other_edit_points() {
        for closed in [false, true] {
            for n in [3usize, 5, 60] {
                let cvs: Vec<Vec3> = (0..n).map(|k| v(k as f32 * 3.0, (k % 3) as f32, ((k * 7) % 5) as f32 * 2.0)).collect();
                for i in [0, n / 2, n - 1] {
                    let target = edit_points(SplineKind::Cubic, closed, &cvs)[i] + v(1.5, -0.5, 2.0);
                    let new = move_edit_point(SplineKind::Cubic, closed, &cvs, i, target);
                    let before = edit_points(SplineKind::Cubic, closed, &cvs);
                    let after = edit_points(SplineKind::Cubic, closed, &new);
                    for k in 0..n {
                        let want = if k == i { target } else { before[k] };
                        assert!(close(after[k], want, 1e-4), "closed={closed} n={n} i={i} k={k}: {} vs {want}", after[k]);
                    }
                    if n == 60 {
                        let far = (i + 30) % n;
                        assert_eq!(new[far], cvs[far], "weit entfernte CVs bleiben bitgleich");
                    }
                }
            }
        }
    }
}
