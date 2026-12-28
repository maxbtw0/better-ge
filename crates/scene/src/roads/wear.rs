//! Ausbesserungen im Asphalt: aufgesetzte Flicken mit oder ohne Bitumenfuge und Netzrisse.

use glam::{Vec2, Vec3};

use super::layout::{JunctionInfo, MedianUse, Plan, SIGN};
use super::mesh::{point, Buf, Mat, Part, PartKind};
use super::pave::{lerp, Dice, Sheet, Spot, STEP};
use super::path::right;
use super::{Network, Wear};

/// Beläge für frische und alte Flicken.
const FRESH: [&str; 3] = ["Asphalt dunkel", "Asphalt dunkel", "Asphalt schwarz"];
const OLD: [&str; 3] = ["Asphalt rötlich", "Asphalt dunkel", "Asphalt hell"];
/// Streifen der Bitumenfuge in `damageRoadDecal` und seine Wiederholung (m).
const SEAM: [f32; 2] = [0.153, 0.187];
const SEAM_REPEAT: f32 = 5.0;

/// Bitumenfuge entlang freier Punkte.
pub(super) fn seam(pts: &[Vec2], width: f32, height: &dyn Fn(Vec2) -> f32, out: &mut Buf) {
    let pts = super::ways::coarse(pts, 0.02);
    let n = pts.len();
    // Jede Fuge zeigt eine andere Stelle des Bilds
    let mut u = (pts[0].x * 0.37 + pts[0].y * 0.61).rem_euclid(1.0);
    out.rows((0..n).map(|i| {
        u += if i > 0 { pts[i].distance(pts[i - 1]) / SEAM_REPEAT } else { 0.0 };
        let side = right((pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]).normalize_or(Vec2::X)) * width * 0.5;
        Some([(-1.0, SEAM[0]), (1.0, SEAM[1])].map(|(k, v)| {
            let q = pts[i] + side * k;
            super::mesh::Vertex { p: Vec3::new(q.x, height(q), q.y), n: Vec3::Y, uv: Vec2::new(u, v), alpha: 1.0 }
        }).to_vec())
    }).collect::<Vec<_>>());
}

/// Bereiche der Straße, deren Belag so alt ist wie sie selbst.
fn old_parts(p: &Plan, junctions: &[JunctionInfo]) -> Vec<(f32, f32)> {
    let mut parts = vec![(1.0, p.path.len() - 1.0)];
    for (j, arm) in p.nodes.iter().map(|&(n, a)| (&junctions[n], &junctions[n].arms[a])).filter(|x| !x.0.is_joint()) {
        if arm.through && j.settings.core.is_empty() {
            continue;
        }
        let (a, b) = (arm.s.min(arm.at(arm.limit)), arm.s.max(arm.at(arm.limit)));
        parts = parts.into_iter().flat_map(|(x, y): (f32, f32)| [(x, y.min(a)), (x.max(b), y)]).collect();
    }
    for z in &p.zebras {
        parts = parts.into_iter().flat_map(|(x, y)| [(x, y.min(z.0 - 0.5)), (x.max(z.1 + 0.5), y)]).collect();
    }
    parts.retain(|(a, b)| b - a > 3.0);
    parts
}

/// Flicken und Risse einer Straße.
pub(super) fn build(p: &Plan, junctions: &[JunctionInfo], net: &Network) -> Vec<Part> {
    let wear: &Wear = &p.road.wear;
    let own = net.road_surface(&p.road);
    if own.loose || wear.patches <= 0.0 && wear.cracks <= 0.0 {
        return Vec::new();
    }
    let parts = old_parts(p, junctions);
    let metres: f32 = parts.iter().map(|(a, b)| b - a).sum();
    let mut dice = Dice::new(wear.seed as i32 ^ (p.road.id as i32).wrapping_mul(7919));
    let half = p.half();
    let height = |q: Vec2| p.height(p.path.project(q).0) + 0.03;
    let raised = |s: f32| matches!(p.median_use(s), Some((MedianUse::Raised, _)));
    // Lage der Mitte: eine Stelle in den erlaubten Bereichen
    let place = |mut x: f32| {
        for (a, b) in &parts {
            if x <= b - a {
                return a + x;
            }
            x -= b - a;
        }
        parts.last().map_or(0.0, |l| l.1)
    };
    let fits = |s: f32, lat: f32, w: f32, l: f32| {
        parts.iter().any(|(a, b)| s - l * 0.5 >= *a && s + l * 0.5 <= *b)
            && [s - l * 0.5, s, s + l * 0.5].iter().all(|&x| lat + w * 0.5 <= p.core(x, 1) - 0.2 && lat - w * 0.5 >= 0.2 - p.core(x, 0) && !raised(x))
    };
    let mut fills: Vec<(String, Buf)> = Vec::new();
    let (mut seams, mut cracks) = (Buf::default(), Buf::default());
    let mut taken: Vec<[f32; 4]> = Vec::new();
    let count = (wear.patches.clamp(0.0, 5.0) * metres / 9.0).round() as usize;
    let size = wear.size.clamp(0.2, 4.0);
    let mut done = 0;
    for _ in 0..count * 6 {
        if done >= count {
            break;
        }
        // Wie auf deutschen Landstraßen: Rechteck in der Rollspur, Streifen am Fahrbahnrand, halbe Fahrbahn
        let (kind, side, s) = (dice.roll(0.0, 1.0), if dice.roll(0.0, 1.0) < 0.5 { 0 } else { 1 }, place(dice.roll(0.0, metres)));
        let lane = p.median(s) * 0.5 + half * 0.5;
        let (w, l, lat) = if kind < 0.55 {
            (dice.roll(1.0, 1.8) * size, dice.roll(2.0, 5.5) * size, lane + dice.roll(-0.5, 0.5))
        } else if kind < 0.8 {
            (dice.roll(0.7, 1.2) * size, dice.roll(6.0, 16.0) * size, p.core(s, side) - 0.45 - 0.6 * size)
        } else {
            (half - 0.55, dice.roll(2.5, 7.0) * size, lane)
        };
        let lat = SIGN[side] * lat;
        let (choice, tar, shift, worn) = (dice.roll(0.0, 1.0), dice.roll(0.0, 1.0) < wear.seams, dice.roll(0.0, 16.0), dice.roll(0.0, 1.0) * wear.age.clamp(0.0, 1.0));
        let free = taken.iter().all(|t| (t[0] - s).abs() >= (t[2] + l) * 0.5 + 0.6 || (t[1] - lat).abs() >= (t[3] + w) * 0.5 + 0.3);
        if w < 0.3 || !free || !fits(s, lat, w, l) {
            continue;
        }
        taken.push([s, lat, l, w]);
        done += 1;
        let names: Vec<&str> = if worn > 0.35 { OLD } else { FRESH }.into_iter().filter(|n| *n != own.name).collect();
        let tex = net.surface(names[((choice * names.len() as f32) as usize).min(names.len() - 1)]);
        let steps = (l / 1.5).ceil().max(1.0) as usize;
        let (mid, band) = ((tex.road[0] + tex.road[1]) * 0.5, tex.road[1] - tex.road[0]);
        let dv = (0.42 * band.abs()).min(w * 0.5 / tex.repeat);
        // Alte Flicken sind am Rand ausgefranst; mit Fuge ist der Rand geschlossen
        let fray = if tar { 0.02 } else { 0.04 + 0.12 * worn };
        let mut along = vec![0.0, fray / l];
        along.extend((1..steps).map(|k| k as f32 / steps as f32));
        along.extend([1.0 - fray / l, 1.0]);
        let across = [-1.0, -1.0 + 2.0 * fray / w, 1.0 - 2.0 * fray / w, 1.0];
        let last = along.len() - 1;
        let rows: Vec<Vec<Spot>> = along.iter().enumerate().map(|(i, x)| across.iter().enumerate().map(|(j, y)| {
            let v = point(p, s + l * (x - 0.5), lat + y * w * 0.5, 0.0);
            let border = i == 0 || i == last || j == 0 || j == 3;
            Spot { q: Vec2::new(v.x, v.z), h: v.y, uv: super::mesh::uv(&tex, shift + l * x, mid + y * dv), a: if border && !tar { 0.0 } else { 1.0 - 0.1 * worn }, up: 0.0 }
        }).collect()).collect();
        let mut sheet = Sheet::default();
        sheet.lattice(&rows, &along, &across, None, &tex, net.blending.detail);
        let at = fills.iter().position(|f| f.0 == tex.name).unwrap_or_else(|| {
            fills.push((tex.name.clone(), Buf::default()));
            fills.len() - 1
        });
        sheet.write(0.025, 1.0, &mut fills[at].1);
        if tar {
            let corner = |x: f32, y: f32| {
                let v = point(p, s + l * (x - 0.5), lat + y * w * 0.5, 0.0);
                Vec2::new(v.x, v.z)
            };
            for y in [-1.0, 1.0] {
                seam(&(0..=steps).map(|i| corner(i as f32 / steps as f32, y)).collect::<Vec<_>>(), 0.09, &height, &mut seams);
            }
            for x in [0.0, 1.0] {
                seam(&[corner(x, 1.0), corner(x, -1.0)], 0.09, &|q| height(q) + STEP, &mut seams);
            }
        }
    }
    // Netzrisse: Ausschnitte aus der unteren Hälfte von roadDecals
    let mut torn: Vec<[f32; 4]> = Vec::new();
    for _ in 0..(wear.cracks.clamp(0.0, 5.0) * metres / 6.0).round() as usize {
        let l = dice.roll(2.0, 5.0);
        let (w, s) = (l * 0.45, place(dice.roll(0.0, metres)));
        let lat = dice.roll(-1.0, 1.0) * (half - w * 0.5 - 0.3).max(0.0);
        let (u, v, back) = (dice.roll(0.0, 0.5), dice.roll(0.0, 0.25), dice.roll(0.0, 1.0) < 0.5);
        if !fits(s, lat, w, l) {
            continue;
        }
        // Risse liegen nie aufeinander
        if torn.iter().any(|t| (t[0] - s).abs() < (t[2] + l) * 0.5 && (t[1] - lat).abs() < (t[3] + w) * 0.5) {
            continue;
        }
        torn.push([s, lat, l, w]);
        let row = |x: f32| {
            let u = u + 0.5 * if back { 1.0 - x } else { x };
            Some([-1.0f32, 1.0].map(|y| super::mesh::Vertex { p: point(p, s + l * (x - 0.5), lat + y * w * 0.5, 0.03 + 2.0 * STEP), n: Vec3::Y, uv: Vec2::new(u, 0.625 + v + y * 0.115), alpha: 1.0 }).to_vec())
        };
        let n = (l / 1.5).ceil() as usize;
        cracks.rows((0..=n).map(|k| row(lerp(0.0, 1.0, k as f32 / n as f32))));
    }
    let over = wear.over_lines;
    let decals: Vec<(Mat, Buf)> = [(Mat::Seam, seams), (Mat::Cracks, cracks)].into_iter().filter(|(_, b)| !b.is_empty()).collect();
    let fills: Vec<(Mat, Buf)> = fills.into_iter().map(|(n, b)| (Mat::Surface(n), b)).collect();
    [("patches", PartKind::Patches { over }, fills), ("seams", PartKind::Seams { over }, decals)].into_iter().filter(|x| !x.2.is_empty())
        .map(|(name, kind, subsets)| Part { name: name.into(), kind, subsets }).collect()
}
