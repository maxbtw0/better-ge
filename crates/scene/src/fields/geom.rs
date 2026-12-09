//! 2D-Geometrie der Feld-Polygone (Welt-x/z). Polygone sind geschlossene Ringe ohne wiederholten Endpunkt.

use glam::Vec2;

/// Doppelte Fläche mit Vorzeichen (Shoelace, Summe `(x₂−x₁)(z₁+z₂)` wie im GE-Skript `getFieldSize`).
/// Positiv = mathematisch positiver Umlauf in (x, z) (x nach rechts, z nach oben aufgetragen) [Test].
pub fn signed_area2(p: &[Vec2]) -> f32 {
    if p.len() < 3 {
        return 0.0;
    }
    let mut s = 0.0f64;
    let mut last = p[p.len() - 1];
    for &q in p {
        s += (last.x as f64 - q.x as f64) * (q.y as f64 + last.y as f64);
        last = q;
    }
    s as f32
}

/// Fläche in m².
pub fn area_m2(p: &[Vec2]) -> f32 {
    (signed_area2(p) * 0.5).abs()
}

/// Fläche in Hektar (GE: `|Σ| / 10 000`, Notiz-Text mit 2 Nachkommastellen) [V mapUS 77/77].
pub fn area_ha(p: &[Vec2]) -> f32 {
    area_m2(p) / 10_000.0
}

/// Punkt im Polygon (even-odd, wie `MapToolkitField.isPointInPolygon2D`).
pub fn contains(p: &[Vec2], q: Vec2) -> bool {
    if p.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = p.len() - 1;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[j]);
        if (a.y > q.y) != (b.y > q.y) {
            let x = (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x;
            if q.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Kleinster Abstand von `q` zu den Kanten.
pub fn edge_distance(p: &[Vec2], q: Vec2) -> f32 {
    let mut best = f32::MAX;
    let mut j = p.len().saturating_sub(1);
    for i in 0..p.len() {
        best = best.min(segment_distance(q, p[j], p[i]));
        j = i;
    }
    best
}

pub fn segment_distance(q: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 { ((q - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t - q).length()
}

/// Achsenparalleles Rechteck (min, max).
pub fn bounds(p: &[Vec2]) -> Option<(Vec2, Vec2)> {
    let first = *p.first()?;
    Some(p.iter().fold((first, first), |(lo, hi), &q| (lo.min(q), hi.max(q))))
}

/// Pole of Inaccessibility („polylabel“): Punkt im Polygon mit größtem Abstand zum Rand, Genauigkeit
/// `precision` m. GE nutzt `MathUtil.getPolygonLabel(vertices, 1)` für Namen/Validierung [H: gleicher Algorithmus].
pub fn polylabel(p: &[Vec2], precision: f32) -> Option<Vec2> {
    let (lo, hi) = bounds(p)?;
    if p.len() < 3 {
        return Some((lo + hi) * 0.5);
    }
    let size = hi - lo;
    let cell = size.x.min(size.y);
    if cell <= 0.0 {
        return Some(lo);
    }
    #[derive(Clone, Copy)]
    struct Cell {
        c: Vec2,
        h: f32,
        d: f32,
        max: f32,
    }
    let mk = |c: Vec2, h: f32| {
        let d = signed_distance(p, c);
        Cell { c, h, d, max: d + h * std::f32::consts::SQRT_2 }
    };
    let mut queue: Vec<Cell> = Vec::new();
    let h = cell * 0.5;
    let mut x = lo.x;
    while x < hi.x {
        let mut y = lo.y;
        while y < hi.y {
            queue.push(mk(Vec2::new(x + h, y + h), h));
            y += cell;
        }
        x += cell;
    }
    // Startwert: Schwerpunkt bzw. Mittelpunkt des Rechtecks
    let mut best = mk(centroid(p).unwrap_or((lo + hi) * 0.5), 0.0);
    let bbox = mk((lo + hi) * 0.5, 0.0);
    if bbox.d > best.d {
        best = bbox;
    }
    let mut iterations = 0;
    while let Some(i) = queue.iter().enumerate().max_by(|a, b| a.1.max.total_cmp(&b.1.max)).map(|(i, _)| i) {
        let c = queue.swap_remove(i);
        iterations += 1;
        if c.d > best.d {
            best = c;
        }
        if c.max - best.d <= precision {
            continue;
        }
        if iterations > 20_000 {
            break;
        }
        let h = c.h * 0.5;
        for o in [Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(-h, h), Vec2::new(h, h)] {
            queue.push(mk(c.c + o, h));
        }
    }
    Some(best.c)
}

/// Abstand zum Rand, positiv innen.
fn signed_distance(p: &[Vec2], q: Vec2) -> f32 {
    let d = edge_distance(p, q);
    if contains(p, q) {
        d
    } else {
        -d
    }
}

/// Flächenschwerpunkt (None bei entarteten Polygonen).
pub fn centroid(p: &[Vec2]) -> Option<Vec2> {
    let mut a = 0.0f64;
    let (mut cx, mut cy) = (0.0f64, 0.0f64);
    let mut j = p.len().checked_sub(1)?;
    for i in 0..p.len() {
        let (pi, pj) = (p[i].as_dvec2(), p[j].as_dvec2());
        let f = pj.x * pi.y - pi.x * pj.y;
        a += f;
        cx += (pj.x + pi.x) * f;
        cy += (pj.y + pi.y) * f;
        j = i;
    }
    if a.abs() < 1e-9 {
        return None;
    }
    Some(Vec2::new((cx / (3.0 * a)) as f32, (cy / (3.0 * a)) as f32))
}

fn triangle_area(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    ((b - a).perp_dot(c - a) * 0.5).abs()
}

/// Visvalingam-Whyatt auf dem geschlossenen Ring: entfernt wiederholt den Punkt mit der kleinsten
/// Dreiecksfläche (mit seinen Nachbarn), solange diese < `threshold` m² ist und mehr als 3 Punkte bleiben.
/// Gibt die Indizes der verbleibenden Punkte (in Originalreihenfolge) zurück. GE: `FieldCourseUtil.
/// visvalingamWhyattSimplification(points, 5)` [H: geschlossener Ring].
pub fn simplify_vw(p: &[Vec2], threshold: f32) -> Vec<usize> {
    let mut keep: Vec<usize> = (0..p.len()).collect();
    while keep.len() > 3 {
        let n = keep.len();
        let (mut best, mut best_area) = (usize::MAX, f32::MAX);
        for i in 0..n {
            let a = triangle_area(p[keep[(i + n - 1) % n]], p[keep[i]], p[keep[(i + 1) % n]]);
            if a < best_area {
                best_area = a;
                best = i;
            }
        }
        if best_area >= threshold {
            break;
        }
        keep.remove(best);
    }
    keep
}

/// Würde [`simplify_vw`] Punkte entfernen? (GE-Warnung „Polygonpunkte zu dicht“.)
pub fn is_reducible(p: &[Vec2], threshold: f32) -> bool {
    p.len() > 3 && simplify_vw(p, threshold).len() < p.len()
}

/// Indizes `i` mit Punkt `i` ≈ Punkt `i−1` (aufeinanderfolgende Duplikate, inkl. letzter/erster).
pub fn duplicate_points(p: &[Vec2], eps: f32) -> Vec<usize> {
    let n = p.len();
    if n < 2 {
        return Vec::new();
    }
    (0..n).filter(|&i| (p[i] - p[(i + n - 1) % n]).length() < eps).collect()
}

/// Sicherheitsrand (GE-Debug: 3 m) je Kante als Viereck nach innen. Richtung aus dem Umlaufsinn.
pub fn inner_frame(p: &[Vec2], width: f32) -> Vec<[Vec2; 4]> {
    let n = p.len();
    if n < 3 {
        return Vec::new();
    }
    // signed_area2 > 0 ⇒ Normale (−dz, dx) zeigt nach innen [Test].
    let s = if signed_area2(p) > 0.0 { 1.0 } else { -1.0 };
    let mut out = Vec::new();
    for i in 0..n {
        let (a, b) = (p[(i + n - 1) % n], p[i]);
        let d = b - a;
        if d.length_squared() == 0.0 {
            continue;
        }
        let nrm = Vec2::new(-d.y, d.x).normalize() * width * s;
        out.push([a, b, b + nrm, a + nrm]);
    }
    out
}

/// Ear Clipping: Dreiecke (Indizes) eines einfachen Polygons (beliebiger Umlauf). Bei Selbstüberschneidung
/// bricht es ab und liefert die bis dahin gefundenen Dreiecke.
pub fn triangulate(p: &[Vec2]) -> Vec<[usize; 3]> {
    let n = p.len();
    if n < 3 {
        return Vec::new();
    }
    let ccw = signed_area2(p) > 0.0; // mathematisch positiv in (x, z); dann perp_dot > 0 ⇔ konvexe Ecke
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    let convex = |a: Vec2, b: Vec2, c: Vec2| {
        let cr = (b - a).perp_dot(c - b);
        if ccw {
            cr > 0.0
        } else {
            cr < 0.0
        }
    };
    let inside = |q: Vec2, a: Vec2, b: Vec2, c: Vec2| {
        let d1 = (b - a).perp_dot(q - a);
        let d2 = (c - b).perp_dot(q - b);
        let d3 = (a - c).perp_dot(q - c);
        let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(neg && pos)
    };
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (p[ia], p[ib], p[ic]);
            if !convex(a, b, c) {
                continue;
            }
            if idx.iter().any(|&j| j != ia && j != ib && j != ic && inside(p[j], a, b, c)) {
                continue;
            }
            out.push([ia, ib, ic]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Eintrag für die Leserichtung.
#[derive(Clone, Copy, Debug)]
pub struct OrderEntry {
    pub center_x: f32,
    pub min_z: f32,
    pub max_z: f32,
}

/// GE „Felder sortieren“: nach minZ sortieren, Felder mit überlappender z-Ausdehnung bilden eine Zeile, in der
/// Zeile nach x-Mitte. `highest_z_first`: Zeilen von großem zu kleinem z. Rückgabe: Indizes in Leserichtung.
pub fn reading_order(entries: &[OrderEntry], highest_z_first: bool) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..entries.len()).collect();
    idx.sort_by(|&a, &b| entries[a].min_z.total_cmp(&entries[b].min_z));
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row_max = f32::MIN;
    for i in idx {
        let e = entries[i];
        if rows.is_empty() || e.min_z > row_max {
            rows.push(Vec::new());
            row_max = e.max_z;
        } else {
            row_max = row_max.max(e.max_z);
        }
        rows.last_mut().expect("Zeile").push(i);
    }
    for r in &mut rows {
        r.sort_by(|&a, &b| entries[a].center_x.total_cmp(&entries[b].center_x));
    }
    if highest_z_first {
        rows.reverse();
    }
    rows.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(s: f32) -> Vec<Vec2> {
        vec![Vec2::new(0.0, 0.0), Vec2::new(s, 0.0), Vec2::new(s, s), Vec2::new(0.0, s)]
    }

    #[test]
    fn area_of_ge_default_field_is_009_ha() {
        assert!((area_ha(&sq(30.0)) - 0.09).abs() < 1e-6);
        let mut r = sq(30.0);
        r.reverse();
        assert!((area_ha(&r) - 0.09).abs() < 1e-6, "Umlaufsinn egal");
    }

    #[test]
    fn contains_and_polylabel_inside() {
        // L-Form: Schwerpunkt liegt außerhalb, polylabel innen
        let l = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 100.0),
            Vec2::new(0.0, 100.0),
        ];
        let c = centroid(&l).unwrap();
        assert!(!contains(&l, c) || edge_distance(&l, c) < 3.0);
        let p = polylabel(&l, 0.5).unwrap();
        assert!(contains(&l, p));
        assert!(edge_distance(&l, p) > 4.0, "{p:?}");
        let s = polylabel(&sq(30.0), 0.1).unwrap();
        assert!((s - Vec2::splat(15.0)).length() < 0.2, "{s:?}");
    }

    #[test]
    fn vw_removes_collinear_points_only() {
        let mut p = sq(100.0);
        p.insert(1, Vec2::new(50.0, 0.01)); // fast auf der Kante
        p.insert(3, Vec2::new(100.0, 50.0)); // exakt auf der Kante
        assert!(is_reducible(&p, 5.0));
        assert_eq!(simplify_vw(&p, 5.0), vec![0, 2, 4, 5]);
        assert!(!is_reducible(&sq(100.0), 5.0));
    }

    #[test]
    fn inner_frame_points_inside_for_both_windings() {
        for rev in [false, true] {
            let mut p = sq(30.0);
            if rev {
                p.reverse();
            }
            for q in inner_frame(&p, 3.0) {
                let mid = (q[2] + q[3]) * 0.5;
                assert!(contains(&p, mid), "rev={rev} {q:?}");
            }
        }
    }

    #[test]
    fn reading_order_groups_rows() {
        let e = |x: f32, z0: f32, z1: f32| OrderEntry { center_x: x, min_z: z0, max_z: z1 };
        // Zeile 1 (z 0..10): x 50, x 10; Zeile 2 (z 20..30): x 5
        let entries = [e(50.0, 0.0, 10.0), e(5.0, 20.0, 30.0), e(10.0, 2.0, 12.0)];
        assert_eq!(reading_order(&entries, false), vec![2, 0, 1]);
        assert_eq!(reading_order(&entries, true), vec![1, 2, 0]);
    }

    #[test]
    fn triangulation_covers_area() {
        let l = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 100.0),
            Vec2::new(0.0, 100.0),
        ];
        for rev in [false, true] {
            let mut p = l.clone();
            if rev {
                p.reverse();
            }
            let t = triangulate(&p);
            assert_eq!(t.len(), 4);
            let sum: f32 = t.iter().map(|&[a, b, c]| triangle_area(p[a], p[b], p[c])).sum();
            assert!((sum - area_m2(&p)).abs() < 1e-2, "{sum}");
        }
    }

    #[test]
    fn duplicates() {
        let p = vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        assert_eq!(duplicate_points(&p, 1e-4), vec![2]);
    }
}
