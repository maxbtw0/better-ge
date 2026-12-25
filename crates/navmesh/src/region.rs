//! Regionen per Wasserscheide auf dem Distanzfeld, danach kleine entfernen und verschmelzen.

use crate::field::CompactField;

const EXPAND_ITERS: usize = 8;

pub fn build(chf: &mut CompactField, min_area: i32, merge_area: i32) {
    let n = chf.y.len();
    let (mut reg, mut dist) = (vec![0u16; n], vec![0u16; n]);
    let mut id = 1u16;
    let mut level = (chf.max_dist as usize + 1) & !1;
    let order: Vec<(i32, i32, usize)> = chf.spans().collect();
    while level > 0 {
        level = level.saturating_sub(2);
        expand(chf, EXPAND_ITERS, level as u16, &mut reg, &mut dist);
        for &(_, _, i) in &order {
            if chf.dist[i] as usize >= level && reg[i] == 0 && chf.walkable[i] && flood(chf, i, level as u16, id, &mut reg, &mut dist) {
                id = id.checked_add(1).unwrap_or(u16::MAX - 1);
            }
        }
    }
    expand(chf, EXPAND_ITERS * 8, 0, &mut reg, &mut dist);
    filter_small(chf, &order, id, min_area, merge_area, &mut reg);
    chf.reg = reg;
}

/// Lässt vorhandene Regionen in freie Zellen ab `level` wachsen.
fn expand(chf: &CompactField, max_iter: usize, level: u16, reg: &mut [u16], dist: &mut [u16]) {
    let mut open: Vec<usize> = (0..reg.len()).filter(|&i| chf.dist[i] >= level && reg[i] == 0 && chf.walkable[i]).collect();
    let mut found = Vec::new();
    let mut iter = 0;
    while !open.is_empty() {
        found.clear();
        open.retain(|&i| {
            let (mut r, mut d2) = (0, 0xFFFFu32);
            for a in (0..4).filter_map(|d| chf.con(i, d)) {
                if chf.walkable[a] && reg[a] > 0 && dist[a] as u32 + 2 < d2 {
                    r = reg[a];
                    d2 = dist[a] as u32 + 2;
                }
            }
            if r != 0 {
                found.push((i, r, d2 as u16));
            }
            r == 0
        });
        if found.is_empty() {
            break;
        }
        for &(i, r, d) in &found {
            reg[i] = r;
            dist[i] = d;
        }
        if level > 0 {
            iter += 1;
            if iter >= max_iter {
                break;
            }
        }
    }
}

fn flood(chf: &CompactField, start: usize, level: u16, r: u16, reg: &mut [u16], dist: &mut [u16]) -> bool {
    let lev = level.saturating_sub(2);
    let mut stack = vec![start];
    reg[start] = r;
    dist[start] = 0;
    let mut count = 0;
    while let Some(c) = stack.pop() {
        // Berührt die Zelle schon eine andere Region (8er-Nachbarschaft), bleibt sie frei
        let other = |i: usize| chf.walkable[i] && reg[i] != 0 && reg[i] != r;
        let touches = (0..4).any(|d| {
            chf.con(c, d).is_some_and(|a| chf.walkable[a] && (other(a) || chf.con(a, d + 1).is_some_and(other)))
        });
        if touches {
            reg[c] = 0;
            continue;
        }
        count += 1;
        for a in (0..4).filter_map(|d| chf.con(c, d)) {
            if chf.walkable[a] && chf.dist[a] >= lev && reg[a] == 0 {
                reg[a] = r;
                dist[a] = 0;
                stack.push(a);
            }
        }
    }
    count > 0
}

#[derive(Clone, Default)]
struct Region {
    id: u16,
    spans: i32,
    visited: bool,
    connections: Vec<u16>,
    floors: Vec<u16>,
}

impl Region {
    fn drop_adjacent(&mut self) {
        let mut i = 0;
        while i < self.connections.len() && self.connections.len() > 1 {
            if self.connections[i] == self.connections[(i + 1) % self.connections.len()] {
                self.connections.remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn add_floor(&mut self, f: u16) {
        if !self.floors.contains(&f) {
            self.floors.push(f);
        }
    }

    fn can_merge(&self, other: &Region) -> bool {
        self.connections.iter().filter(|&&c| c == other.id).count() <= 1 && !self.floors.contains(&other.id)
    }

    fn replace(&mut self, old: u16, new: u16) {
        let mut changed = false;
        for c in self.connections.iter_mut().filter(|c| **c == old) {
            *c = new;
            changed = true;
        }
        self.floors.iter_mut().filter(|f| **f == old).for_each(|f| *f = new);
        if changed {
            self.drop_adjacent();
        }
    }
}

fn neighbour_region(chf: &CompactField, reg: &[u16], i: usize, dir: usize) -> u16 {
    chf.con(i, dir).map_or(0, |a| reg[a])
}

/// Folge der Nachbarregionen entlang des Umrisses.
fn walk(chf: &CompactField, reg: &[u16], start: usize, start_dir: usize) -> Vec<u16> {
    let (mut i, mut dir) = (start, start_dir);
    let mut cur = neighbour_region(chf, reg, i, dir);
    let mut out = vec![cur];
    for _ in 1..40_000 {
        let r = neighbour_region(chf, reg, i, dir);
        if r != reg[i] {
            if r != cur {
                cur = r;
                out.push(r);
            }
            dir = (dir + 1) & 3;
        } else {
            match chf.con(i, dir) {
                Some(a) => i = a,
                None => return out,
            }
            dir = (dir + 3) & 3;
        }
        if i == start && dir == start_dir {
            break;
        }
    }
    let mut r = Region { connections: out, ..Default::default() };
    r.drop_adjacent();
    r.connections
}

fn filter_small(chf: &CompactField, order: &[(i32, i32, usize)], ids: u16, min_area: i32, merge_area: i32, reg: &mut [u16]) {
    let mut regions: Vec<Region> = (0..ids).map(|id| Region { id, ..Default::default() }).collect();
    for &(x, y, i) in order {
        let r = reg[i];
        if r == 0 {
            continue;
        }
        let (a, b) = chf.cells[(x + y * chf.w) as usize];
        let region = &mut regions[r as usize];
        region.spans += 1;
        for j in (a as usize..b as usize).filter(|&j| j != i && reg[j] != 0) {
            region.add_floor(reg[j]);
        }
        if region.connections.is_empty() {
            if let Some(dir) = (0..4).find(|&d| neighbour_region(chf, reg, i, d) != r) {
                region.connections = walk(chf, reg, i, dir);
            }
        }
    }
    // Zusammenhängende Inseln unter der Mindestgröße entfernen
    for i in 1..regions.len() {
        if regions[i].spans == 0 || regions[i].visited {
            continue;
        }
        let (mut spans, mut stack, mut trace) = (0, vec![i], Vec::new());
        regions[i].visited = true;
        while let Some(r) = stack.pop() {
            spans += regions[r].spans;
            trace.push(r);
            for c in regions[r].connections.clone() {
                let n = &mut regions[c as usize];
                if !n.visited && n.id != 0 {
                    stack.push(n.id as usize);
                    n.visited = true;
                }
            }
        }
        if spans < min_area {
            for r in trace {
                regions[r].spans = 0;
                regions[r].id = 0;
            }
        }
    }
    // Kleine und ganz umschlossene Regionen mit dem kleinsten Nachbarn verschmelzen
    loop {
        let mut merged = 0;
        for i in 0..regions.len() {
            let r = &regions[i];
            if r.id == 0 || r.spans == 0 || (r.spans > merge_area && r.connections.contains(&0)) {
                continue;
            }
            let (mut smallest, mut target) = (0x0FFF_FFFF, r.id);
            for &c in &r.connections {
                let m = &regions[c as usize];
                if m.id != 0 && m.spans < smallest && r.can_merge(m) && m.can_merge(r) {
                    smallest = m.spans;
                    target = m.id;
                }
            }
            let old = r.id;
            if target != old && merge(&mut regions, target as usize, i) {
                for r in regions.iter_mut().filter(|r| r.id != 0) {
                    if r.id == old {
                        r.id = target;
                    }
                    r.replace(old, target);
                }
                merged += 1;
            }
        }
        if merged == 0 {
            break;
        }
    }
    // Lückenlos neu nummerieren
    let mut map = vec![0u16; regions.len()];
    let mut next = 0;
    for r in &regions {
        if r.id != 0 && map[r.id as usize] == 0 {
            next += 1;
            map[r.id as usize] = next;
        }
    }
    reg.iter_mut().for_each(|r| *r = map[regions[*r as usize].id as usize]);
}

fn merge(regions: &mut [Region], a: usize, b: usize) -> bool {
    let (aid, bid) = (regions[a].id, regions[b].id);
    let (ac, bc) = (regions[a].connections.clone(), regions[b].connections.clone());
    let (Some(ia), Some(ib)) = (ac.iter().position(|&c| c == bid), bc.iter().position(|&c| c == aid)) else {
        return false;
    };
    let rest = |c: &[u16], at: usize| (0..c.len() - 1).map(|i| c[(at + 1 + i) % c.len()]).collect::<Vec<_>>();
    let mut connections = rest(&ac, ia);
    connections.extend(rest(&bc, ib));
    // b behält Id und Etagen, nur Fläche und Verbindungen wandern
    let spans = std::mem::take(&mut regions[b].spans);
    regions[b].connections.clear();
    let floors = regions[b].floors.clone();
    let a = &mut regions[a];
    a.connections = connections;
    a.drop_adjacent();
    floors.into_iter().for_each(|f| a.add_floor(f));
    a.spans += spans;
    true
}
