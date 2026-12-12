//! Splines der `.i3d.shapes` (Typ 2 kubisch, Typ 6 linear): Auswertung, Edit Points, Längen, Bearbeitung.
//!
//! GE speichert pro Spline **Control Vertices** (CVs, lokal zum Shape-Node). Auf der Kurve liegt zu jedem CV
//! genau ein **Edit Point** (EP): `getSplineEP(spline, i)` läuft in den GE-Skripten über
//! `0 .. getSplineNumOfCV(spline) - 1` (`MapToolkitUtils.alignSplineToCollision`), `setSplineEP`/`setSplineCV` setzen
//! beide getrennt. [V GE-Skripte]
//!
//! Kurve – **Hypothese [H]**, gestützt durch einen GE-Screenshot (der mittlere EP liegt bei
//! (S + 4·CV + E) / 6, die Endtangenten zeigen auf den blauen CV): kubische Splines sind uniforme kubische
//! B-Splines. Offene Splines sind durch dreifache End-CVs geklemmt (Kurve beginnt im ersten und endet im
//! letzten CV, Endtangente zeigt zum Nachbar-CV); geschlossene sind periodisch. Damit gilt
//! `EP_i = (P_{i-1} + 4·P_i + P_{i+1}) / 6`, an offenen Enden `EP = P`. Lineare Splines: EP = CV.
//! Die Randbedingung (dreifache CVs vs. gespiegelte Phantompunkte) entscheidet GE-Test T10 über die
//! angezeigten EP-Abstände.

use glam::Vec3;
use shapes::SplineKind;

/// Ausgewertete Spline: Segmentpunkte (bei kubisch inkl. Padding) und Knoten der EPs.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    kind: SplineKind,
    /// Kubisch: B-Spline-Kontrollpunktfolge (Segment s nutzt `q[s..s + 4]`); linear: Polygonpunkte.
    q: Vec<Vec3>,
    /// Knoten (Segmentgrenze) jedes EP.
    ep_knot: Vec<usize>,
}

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
        if n == 0 {
            return Curve { kind, q: Vec::new(), ep_knot: Vec::new() };
        }
        match kind {
            SplineKind::Linear => {
                let mut q = cvs.to_vec();
                if closed && n >= 3 {
                    q.push(cvs[0]);
                }
                Curve { kind, q, ep_knot: (0..n).collect() }
            }
            SplineKind::Cubic if closed && n >= 3 => {
                let mut q = Vec::with_capacity(n + 3);
                q.push(cvs[n - 1]);
                q.extend_from_slice(cvs);
                q.push(cvs[0]);
                q.push(cvs[1]);
                Curve { kind, q, ep_knot: (0..n).collect() }
            }
            SplineKind::Cubic => {
                let mut q = Vec::with_capacity(n + 4);
                q.extend([cvs[0]; 2]);
                q.extend_from_slice(cvs);
                q.extend([cvs[n - 1]; 2]);
                // Knoten k liegt bei q[k + 1]: CV0 → 0, innere CVs → i + 1, letzter CV → n + 1
                let ep_knot = (0..n).map(|i| if i == 0 { 0 } else if i == n - 1 { n + 1 } else { i + 1 }).collect();
                Curve { kind, q, ep_knot }
            }
        }
    }

    /// Kurve aus einer gespeicherten Spline (CVs ggf. vorher transformieren: B-Splines sind affin invariant).
    pub fn of(s: &shapes::Spline, transform: impl Fn(Vec3) -> Vec3) -> Curve {
        let cvs: Vec<Vec3> = s.points.iter().map(|&p| transform(Vec3::from(p))).collect();
        Curve::new(s.kind, s.is_closed(), &cvs)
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

    fn segment_length(&self, seg: usize) -> f32 {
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

    /// Gesamtlänge (bei geschlossenen Splines einmal rundherum).
    pub fn length(&self) -> f32 {
        self.knot_lengths().last().copied().unwrap_or(0.0)
    }
}

/// Edit Points der gespeicherten CVs.
pub fn edit_points(kind: SplineKind, closed: bool, cvs: &[Vec3]) -> Vec<Vec3> {
    Curve::new(kind, closed, cvs).edit_points()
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
        assert_eq!(c.segments(), 4);
        let ep = c.edit_points();
        assert_eq!(ep.len(), 3);
        assert!(close(ep[0], cvs[0], 1e-6));
        assert!(close(ep[2], cvs[2], 1e-6));
        assert!(close(ep[1], (cvs[0] + 4.0 * cvs[1] + cvs[2]) / 6.0, 1e-5));
        let poly = c.polyline(8);
        assert!(close(poly[0], cvs[0], 1e-6) && close(*poly.last().unwrap(), cvs[2], 1e-5));
        // Endtangenten zeigen zum mittleren CV (Richtung S → E)
        let t0 = (c.eval(0, 0.5) - cvs[0]).normalize();
        assert!(t0.dot((cvs[1] - cvs[0]).normalize()) > 0.999, "{t0}");
        let t1 = (cvs[2] - c.eval(c.segments() - 1, 0.5)).normalize();
        assert!(t1.dot((cvs[2] - cvs[1]).normalize()) > 0.999, "{t1}");
    }

    #[test]
    fn lengths_match_a_fine_polyline() {
        let cvs = [v(0.0, 0.0, 0.0), v(2.0, 0.0, 8.0), v(10.0, 0.0, 0.0)];
        let c = Curve::new(SplineKind::Cubic, false, &cvs);
        let poly = c.polyline(4000);
        let fine: f32 = poly.windows(2).map(|w| w[0].distance(w[1])).sum();
        assert!((c.length() - fine).abs() < 1e-3, "{} vs {fine}", c.length());
        let d = c.ep_distances();
        assert_eq!(d[0], 0.0);
        assert!((d[1] - 6.515).abs() < 2e-3, "{d:?}");
        assert!((d[2] - 15.458).abs() < 2e-3, "{d:?}");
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
