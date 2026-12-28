// Kreuzungsbelag aus überlappenden Lagen. Jede Lage ist ein Netz mit UV und Deckkraft je Ecke, mehr braucht das Spiel nicht:
//   1. Hauptstraße läuft als Band ungebrochen durch.
//   2. Jede Einmündung läuft als Band bis in die Hauptstraße. Wo ihr eigener Belag beginnt und wie hart, ist einstellbar.
//   3. Rundungen: Asphalt läuft in Richtung der Einmündung weiter, nur ein schmaler Streifen folgt dem Rand. Bei Feldwegen
//      und großen Radien folgt der ganze Belag dem Rand wie Fahrspuren.
//   4. Abbiegestreifen: eigener Streifen am Rand, das Band der Straße behält seine Breite.
// Gegen Wiederholung besteht jedes Band aus Abschnitten, die zufällig andere Stellen der Textur zeigen und fleckig ineinander
// übergehen (`cells`). Lagen, die aneinander anschließen, benutzen dieselben Abschnitte und haben dort dieselben UV.
// Zum Schluss werden Ecken entfernt, ohne die das Netz gleich aussieht (`simplify`).
// y zeigt nach oben, "links" = +1, Bogenlänge s in Metern.
"use strict";
const FADE = 0.25;

const add = (a, b, k = 1) => [a[0] + b[0] * k, a[1] + b[1] * k];
const sub = (a, b) => [a[0] - b[0], a[1] - b[1]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1];
const len = a => Math.hypot(a[0], a[1]);
const norm = a => { const l = len(a) || 1; return [a[0] / l, a[1] / l]; };
const left = d => [-d[1], d[0]];
const lerp = (a, b, t) => a + (b - a) * t;
const clamp = (x, a, b) => Math.min(b, Math.max(a, x));
const smooth = x => { x = clamp(x, 0, 1); return x * x * (3 - 2 * x); };
const rad = Math.PI / 180;

function hash(x, y, k) {
  let h = Math.imul(x, 374761393) + Math.imul(y, 668265263) + Math.imul(k, 2147483647 ^ 1274126177) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}
/** Weiches Rauschen 0..1, `size` = Fleckengröße (m). */
function noise(p, size, seed) {
  const x = p[0] / size, y = p[1] / size, i = Math.floor(x), j = Math.floor(y);
  const u = smooth(x - i), v = smooth(y - j);
  return lerp(lerp(hash(i, j, seed), hash(i + 1, j, seed), u), lerp(hash(i, j + 1, seed), hash(i + 1, j + 1, seed), u), v);
}

/** Unregelmäßige Flecken 0..1: gedreht und verbogen, damit das Raster des Rauschens nicht sichtbar wird. */
function blotch(p, size, seed) {
  const q = [p[0] * 0.8 - p[1] * 0.6, p[0] * 0.6 + p[1] * 0.8];
  const w = [q[0] + size * (noise(q, size * 0.6, seed + 50) - 0.5), q[1] + size * (noise(q, size * 0.6, seed + 90) - 0.5)];
  return 0.65 * noise(w, size, seed) + 0.35 * noise(w, size * 0.4, seed + 130);
}

class Path {
  constructor(pts, closed = false) {
    this.closed = closed;
    this.p = pts.filter((q, i) => i === 0 || len(sub(q, pts[i - 1])) > 1e-4);
    if (closed) this.p.push(this.p[0]);
    this.s = [0];
    for (let i = 1; i < this.p.length; i++) this.s.push(this.s[i - 1] + len(sub(this.p[i], this.p[i - 1])));
    this.len = this.s[this.s.length - 1];
    const n = this.p.length;
    this.d = this.p.map((_, i) => {
      if (closed) return norm(sub(this.p[i % (n - 1) + 1], this.p[(i - 1 + n - 1) % (n - 1)]));
      return norm(sub(this.p[Math.min(i + 1, n - 1)], this.p[Math.max(i - 1, 0)]));
    });
  }
  at(s) {
    if (this.closed) s = ((s % this.len) + this.len) % this.len;
    const n = this.p.length;
    if (s <= 0) return { p: add(this.p[0], this.d[0], s), d: this.d[0] };
    if (s >= this.len) return { p: add(this.p[n - 1], this.d[n - 1], s - this.len), d: this.d[n - 1] };
    let a = 0, b = n - 1;
    while (b - a > 1) { const m = (a + b) >> 1; if (this.s[m] <= s) a = m; else b = m; }
    const t = (s - this.s[a]) / (this.s[b] - this.s[a]);
    return { p: [lerp(this.p[a][0], this.p[b][0], t), lerp(this.p[a][1], this.p[b][1], t)], d: norm([lerp(this.d[a][0], this.d[b][0], t), lerp(this.d[a][1], this.d[b][1], t)]) };
  }
  side(s, lat) { const { p, d } = this.at(s); return add(p, left(d), lat); }
  /** Bogenlänge und seitliche Lage (links positiv). An den Enden gerade verlängert. */
  project(q) {
    let best = 1e18, out = null;
    for (let i = 0; i + 1 < this.p.length; i++) {
      const a = this.p[i], e = sub(this.p[i + 1], a), l2 = dot(e, e);
      let t = dot(sub(q, a), e) / l2;
      const lo = !this.closed && i === 0 ? -1e9 : 0, hi = !this.closed && i + 2 === this.p.length ? 1e9 : 1;
      t = clamp(t, lo, hi);
      const c = add(a, e, t), r = sub(q, c), d2 = dot(r, r);
      if (d2 < best) { best = d2; out = [this.s[i] + t * Math.sqrt(l2), Math.sign(e[0] * r[1] - e[1] * r[0]) * Math.sqrt(d2)]; }
    }
    return { s: out[0], lat: out[1] };
  }
}

/** Übergang von `a` (Richtung da) nach `b` (Richtung db), wie `walk::arc`. */
function arc(a, da, b, db, step = 0.5) {
  const chord = len(sub(b, a)), ang = Math.acos(clamp(dot(da, db), -1, 1));
  const k = ang < 0.05 ? chord / 3 : 4 / 3 * Math.tan(ang / 4) * chord / (2 * Math.sin(ang / 2));
  const c0 = add(a, da, k), c1 = add(b, db, -k), n = Math.max(6, Math.ceil(chord * 1.2 / step)), out = [];
  for (let i = 0; i <= n; i++) {
    const t = i / n, u = 1 - t, w = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
    out.push([0, 1].map(x => a[x] * w[0] + c0[x] * w[1] + c1[x] * w[2] + b[x] * w[3]));
  }
  return out;
}

/** Letzter Schnitt zweier Linienzüge [{q, s}], gemessen an `a`. */
function crossing(a, b) {
  for (let i = a.length - 2; i >= 0; i--) {
    const p = a[i].q, r = sub(a[i + 1].q, p);
    for (let j = 0; j + 1 < b.length; j++) {
      const q = b[j].q, e = sub(b[j + 1].q, q), det = r[0] * e[1] - r[1] * e[0];
      if (Math.abs(det) < 1e-9) continue;
      const w = sub(q, p), t = (w[0] * e[1] - w[1] * e[0]) / det, u = (w[0] * r[1] - w[1] * r[0]) / det;
      if (t >= 0 && t <= 1 && u >= 0 && u <= 1) return [lerp(a[i].s, a[i + 1].s, t), lerp(b[j].s, b[j + 1].s, u)];
    }
  }
  return null;
}

/** Baut Achsen, Rundungen und Fahrbahnränder. */
function layout(cfg) {
  const L = cfg.length, ring = cfg.kind === "ring";
  const armLine = (a, from, start) => {
    const pts = []; let p = from, h = a.angle * rad;
    for (let s = start; s <= L + 1e-6; s += 1) {
      pts.push(p);
      if (s >= 8) h += a.bend * rad / Math.max(1, L - 8);
      p = add(p, [Math.cos(h), Math.sin(h)]);
    }
    return pts;
  };
  const flare = (a, d) => a.flare / 2 * (1 - smooth((d - 14) / 14));
  // Abbiegestreifen: ab `d0` vor der Kreuzung volle Breite, danach verzieht sich die Fahrbahn auf `taper` Metern
  const d0 = cfg.radius + 5, LW = cfg.laneWidth;
  const lane = a => { const k = Math.min(1, (L - 4 - d0) / (a.laneLength + cfg.taper)); return { len: a.laneLength * k, taper: cfg.taper * k }; };
  const own = (a, d) => { const { len, taper } = lane(a); return 1 - smooth((d - d0 - len) / taper); };
  const hand = cfg.leftHand ? -1 : 1; // Seite des Verkehrs zur Kreuzung hin, bei Blick von der Kreuzung weg
  const roads = [];
  let main, sides, centre = 0;
  if (ring) {
    const r = Math.max(cfg.ringRadius - cfg.ringWidth / 2, 3), n = Math.ceil(2 * Math.PI * r / 0.8);
    const pts = Array.from({ length: n }, (_, i) => [r * Math.cos(i / n * 2 * Math.PI), r * Math.sin(i / n * 2 * Math.PI)]);
    main = { path: new Path(pts, true), base: () => cfg.ringWidth / 2, median: () => 0, ext: () => 0, surface: cfg.ringSurface, main: true, ring: true, lines: cfg.ringLines };
    sides = cfg.arms.map((a, i) => ({ a, i }));
  } else {
    let ia = clamp(cfg.main[0], 0, cfg.arms.length - 1), ib = clamp(cfg.main[1], 0, cfg.arms.length - 1);
    if (ia === ib) ib = (ia + 1) % cfg.arms.length;
    const A = cfg.arms[ia], B = cfg.arms[ib], pa = armLine(A, [0, 0], 0), pb = armLine(B, [0, 0], 0);
    const da = [Math.cos(A.angle * rad), Math.sin(A.angle * rad)], db = [Math.cos(B.angle * rad), Math.sin(B.angle * rad)];
    const turn = Math.acos(clamp(-dot(da, db), -1, 1)), cut = turn < 0.02 ? 0 : clamp(cfg.mainRadius * Math.tan(turn / 2), 1, L * 0.5);
    const k = Math.round(cut), mid = k > 0 ? arc(pa[k], norm(sub(pa[k - 1], pa[k])), pb[k], norm(sub(pb[k], pb[k - 1])), 0.7) : [[0, 0]];
    const path = new Path([...pa.slice(k + 1).reverse(), ...mid, ...pb.slice(k + 1)]);
    centre = path.project([0, 0]).s;
    const base = s => lerp(A.width / 2, B.width / 2, smooth((s - centre + 6) / 12));
    // Mittlerer Streifen für Linksabbieger. Gegenüber ohne eigenen Streifen läuft er als Sperrfläche aus
    const median = s => {
      const [e, o] = s < centre ? [A, B] : [B, A], d = Math.abs(s - centre);
      return e.left ? LW * own(e, d) : o.left ? LW * (1 - smooth((d - d0) / cfg.taper)) : 0;
    };
    const ext = (s, side) => {
      let x = median(s) / 2 + lerp(flare(A, Math.abs(s - centre)), flare(B, Math.abs(s - centre)), smooth((s - centre + 6) / 12));
      for (const [a, dir] of [[A, -1], [B, 1]]) if (a.right && side === dir * hand && main.turn[side] != null) {
        const d = (s - main.turn[side]) * dir; x += LW * (d < 0 ? smooth(1 + d / 2) : own(a, d));
      }
      return x;
    };
    main = { path, base, median, ext, turn: {}, surface: A.surface, main: true, lines: A.lines, arms: [ia, ib], ends: [A, B] };
    if (B.surface !== A.surface) main.second = B.surface;
    sides = cfg.arms.map((a, i) => ({ a, i })).filter(x => x.i !== ia && x.i !== ib);
  }
  roads.push(main);
  const M = main.path;
  for (const { a, i } of sides) {
    const dir = [Math.cos(a.angle * rad), Math.sin(a.angle * rad)];
    const s0 = ring ? M.project(add([0, 0], dir, cfg.ringRadius)).s : centre + a.offset;
    const from = M.at(s0).p, pts = armLine(a, from, 0);
    const path = new Path(pts);
    const side = ring ? -1 : Math.sign(M.project(path.at(12).p).lat) || 1;
    const median = s => a.left && !ring ? LW * own(a, Math.max(s, 0)) : 0;
    const ext = (s, x) => median(s) / 2 + flare(a, s) + (a.right && !ring && x === hand ? LW * own(a, Math.max(s, 0)) : 0);
    roads.push({ path, base: () => a.width / 2, median, ext, surface: a.surface, lines: a.lines, arm: i, side, s0, a });
  }
  // Stärkere Straße zuerst: breiter gewinnt, Feldwege zuletzt
  for (const r of roads) r.half = (s, side) => r.base(s) + (side ? r.ext(s, Math.sign(side)) : 0);
  if (!ring) for (const [dir, pick] of [[-1, Math.min], [1, Math.max]]) { // Rechtsabbieger enden an der ersten Einmündung ihrer Seite
    const at = roads.slice(1).filter(r => r.side === dir * hand).map(r => r.s0);
    if (at.length) main.turn[dir * hand] = pick(...at);
  }
  const rank = r => (SURFACES[r.surface].dirt ? 0 : 100) + r.base(0);
  const branch = roads.slice(1).sort((x, y) => rank(y) - rank(x));
  roads.splice(1, roads.length - 1, ...branch);
  roads.forEach((r, i) => { r.id = i; });

  const edgeLine = (r, side, off, a, b, step = 0.7) => {
    const n = Math.max(2, Math.ceil((b - a) / step)), out = [];
    for (let i = 0; i <= n; i++) { const s = lerp(a, b, i / n); out.push({ s, q: r.path.side(s, side * (r.half(s, side) + off)) }); }
    return out;
  };
  const rims = [], corners = [];
  const edges = [];
  const line = (r, side, a, b) => { if (b - a > 0.05) { edges.push({ r, side, a, b }); rims.push(edgeLine(r, side, 0, a, b, 0.5).map(x => x.q)); } };
  /** Rundung zwischen Straße r (Rand `side`) und t (Rand `other`). Zu große Radien werden verkleinert. */
  const corner = (r, side, t, other, want) => {
    for (let R = want; R > 0.2; R *= 0.85) {
      const hit = crossing(edgeLine(r, side, R, -2 * r.half(0, 1) - 2 - R * 0.6, r.path.len), edgeLine(t, other, R, 0, t.path.len));
      if (hit && hit[0] < r.path.len - 4 && (t.path.closed || hit[1] > 2 && hit[1] < t.path.len - 2)) return { r, side, t, other, R, s: hit[0], st: hit[1] };
    }
    return null;
  };
  const radius = a => a.radius > 0 ? a.radius : cfg.radius;
  // Lage der beiden Ecken jeder Einmündung an der Hauptstraße. Rechte Ecke der Einmündung liegt links von ihr in +s.
  for (const r of branch) {
    r.corner = { [1]: corner(r, 1, main, r.side, radius(r.a)), [-1]: corner(r, -1, main, r.side, radius(r.a)) };
    r.plus = r.side > 0 ? -1 : 1;
  }
  const gaps = { 1: [], [-1]: [] };
  for (const side of [1, -1]) {
    const list = branch.filter(r => r.side === side && r.corner[1] && r.corner[-1]).map(r => ({ r, lo: r.corner[-r.plus], hi: r.corner[r.plus] }));
    list.sort((x, y) => (x.lo.st + x.hi.st) - (y.lo.st + y.hi.st));
    if (ring) list.sort((x, y) => x.r.s0 - y.r.s0);
    const n = list.length;
    const joined = list.map(() => false);
    for (let k = 0; k < n; k++) {
      const x = list[k], y = list[(k + 1) % n];
      if (n < 2 || (!ring && k === n - 1)) continue;
      let gap = y.lo.st - x.hi.st;
      if (ring) { gap = ((gap % M.len) + M.len) % M.len; if (gap > M.len * 0.8) gap -= M.len; }
      if (gap >= 0.3) continue;
      const [r, t] = x.r.id > y.r.id ? [x.r, y.r] : [y.r, x.r];
      const [rs, ts] = r === x.r ? [r.plus, -t.plus] : [-r.plus, t.plus];
      const direct = corner(r, rs, t, ts, Math.min(radius(r.a), radius(t.a)));
      if (direct) { joined[k] = true; x.hiDirect = y.loDirect = direct; corners.push(direct); }
    }
    list.forEach((x, k) => {
      if (!x.hiDirect) corners.push(x.hi);
      if (!x.loDirect) corners.push(x.lo);
      const loAt = x.lo.st, hiAt = x.hi.st;
      gaps[side].push([loAt, joined[k] ? Math.max(hiAt, list[(k + 1) % n].lo.st) : hiAt]);
      for (const [c, s] of [[x.hiDirect || x.hi, x.r.plus], [x.loDirect || x.lo, -x.r.plus]]) line(x.r, s, c.r === x.r ? c.s : c.st, x.r.path.len);
    });
  }
  for (const c of corners) {
    const a = c.r.path.side(c.s, c.side * c.r.half(c.s, c.side)), da = c.r.path.at(c.s).d.map(v => -v);
    const b = c.t.path.side(c.st, c.other * c.t.half(c.st, c.other)), dt = c.t.path.at(c.st).d;
    // Weiter in die Richtung, die vom Schnitt der beiden Achsen weg zeigt
    c.out = c.t.main ? (c.side === c.r.plus ? 1 : -1) : 1;
    c.da = da; c.db = dt.map(v => v * c.out);
    c.pts = arc(a, da, b, c.db, 0.45);
    // Neben einer Verziehung kann der Bogen kurz in der Fahrbahn liegen, dort ist er kein Rand
    const within = q => roads.some(r => { const p = r.path.project(q); return p.s > 0 && p.s < r.path.len && Math.abs(p.lat) < r.half(p.s, p.lat) - 0.6; });
    let run = []; for (const q of [...c.pts, null]) { if (q && !within(q)) run.push(q); else { if (run.length > 1) rims.push(run); run = []; } }
    // Fläche der Rundung: vom Bogen über die Achsen beider Straßen zurück
    const axis = (r, a, b) => Array.from({ length: 25 }, (_, k) => r.path.at(lerp(a, b, k / 24)).p);
    c.poly = [...c.pts, ...axis(c.t, c.st, c.t.main ? c.r.s0 + (ring ? Math.round((c.st - c.r.s0) / M.len) * M.len : 0) : 0), ...axis(c.r, 0, c.s)];
  }
  for (const side of [1, -1]) {
    if (ring) {
      // Randstücke zwischen den Mündungen; ohne Mündung der ganze Kreis
      const g = gaps[side].map(([a, b]) => [((a % M.len) + M.len) % M.len, ((b % M.len) + M.len) % M.len]);
      if (!g.length) line(main, side, 0, M.len);
      g.forEach((x, k) => { const to = g[(k + 1) % g.length][0], span = ((to - x[1]) % M.len + M.len) % M.len; if (span < M.len * 0.8 || g.length === 1) line(main, side, x[1], x[1] + span); });
      continue;
    }
    let at = 0;
    for (const [a, b] of gaps[side].sort((x, y) => x[0] - y[0])) { line(main, side, at, a); at = Math.max(at, b); }
    line(main, side, at, M.len);
  }
  const inside = q => roads.some(r => { const p = r.path.project(q); return p.s >= 0 && p.s <= r.path.len && Math.abs(p.lat) <= r.half(p.s, p.lat) + 0.05; }) || corners.some(({ poly }) => {
    let on = false;
    for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) if (poly[i][1] > q[1] !== poly[j][1] > q[1] && q[0] < (poly[j][0] - poly[i][0]) * (q[1] - poly[i][1]) / (poly[j][1] - poly[i][1]) + poly[i][0]) on = !on;
    return on;
  });
  return { roads, main, branch, corners, rims, edges, centre, gaps, inside, d0, lane, hand };
}

/** Entfernung zum nächsten Fahrbahnrand, über Zellen beschleunigt. */
function rimField(rims) {
  const cell = 2, map = new Map(), key = (i, j) => i * 100003 + j;
  for (const r of rims) for (let i = 0; i + 1 < r.length; i++) {
    const seg = [r[i], r[i + 1]], x = Math.floor((seg[0][0] + seg[1][0]) / 2 / cell), y = Math.floor((seg[0][1] + seg[1][1]) / 2 / cell);
    for (let u = -1; u <= 1; u++) for (let v = -1; v <= 1; v++) { const k = key(x + u, y + v); if (!map.has(k)) map.set(k, []); map.get(k).push(seg); }
  }
  return q => {
    let best = 4;
    for (const [a, b] of map.get(key(Math.floor(q[0] / cell), Math.floor(q[1] / cell))) || []) {
      const e = sub(b, a), t = clamp(dot(sub(q, a), e) / (dot(e, e) || 1), 0, 1), d = len(sub(q, add(a, e, t)));
      if (d < best) best = d;
    }
    return best;
  };
}

/** Deckkraft, bei der das Mischrauschen des Spiels (blendingNoise) gerade den Anteil `c` der Fläche zeigt. Das Rauschen ist
 *  um 0,43 gehäuft; ohne Ausgleich wären weiche Übergänge nur ein Drittel so breit wie eingestellt. */
const QUANTILES = [1, 0.639, 0.569, 0.518, 0.475, 0.431, 0.388, 0.341, 0.29, 0.22, -0.05];
function spread(c) { if (c <= 0.001) return 0; if (c >= 0.999) return 1; const i = Math.floor(c * 10); return clamp(0.95 - lerp(QUANTILES[i], QUANTILES[i + 1], c * 10 - i), 0, 1); }

class Mesh {
  constructor(surface, name) { this.surface = surface; this.name = name; this.v = []; this.i = []; this.count = 0; }
  vertex(q, uv, alpha) { this.v.push(q[0], q[1], uv[0], uv[1], alpha); return this.count++; }
  /** Zeilen gleich langer Ecken; ganz durchsichtige Vierecke entfallen. `cut` schneidet den Belag an einer Linie ab,
   *  `tol` > 0 vereinfacht das Netz. */
  rows(rows, cut = null, tol = 0) {
    const vs = [], tris = [], ids = new Map(), get = (i, j) => { const k = i * 1000 + j; if (!ids.has(k)) { ids.set(k, vs.length); const [q, uv, a] = rows[i][j]; vs.push([q[0], q[1], uv[0], uv[1], a]); } return ids.get(k); };
    for (let i = 0; i + 1 < rows.length; i++) for (let j = 0; j + 1 < rows[i].length; j++) {
      if (rows[i][j][2] + rows[i][j + 1][2] + rows[i + 1][j][2] + rows[i + 1][j + 1][2] < 0.004) continue;
      const a = get(i, j), b = get(i, j + 1), c = get(i + 1, j + 1), d = get(i + 1, j);
      tris.push([a, b, c], [a, c, d]);
    }
    this.add(vs, tris, cut, tol);
  }
  /** Wie `rows`, lässt aber nur ganze Querreihen und Längslinien weg, die `ss`/`xs` (Lage längs/quer) zwischen ihren
   *  Nachbarn nicht vermisst. Ergibt ein sauberes Band aus Vierecken. */
  lattice(rows, ss, xs, cut = null, tol = 0) {
    if (tol > 0) {
      const surf = SURFACES[this.surface], lim = [0.03, 0.03, 0.06 / surf.repeat, 0.06 / surf.repeat, 0.14, 0.1].map(x => x * tol);
      const flat = rows.map(r => r.map(([q, uv, a]) => [q[0], q[1], uv[0], uv[1], spread(a), cut ? clamp(cut.f(q), cut.lo - 1, cut.hi + 1) : 0])); // auch der Verlauf der Schnittlinie zählt
      const pick = (n, pos, same) => { // längste Schritte, bei denen jede ausgelassene Linie passt
        const keep = [0];
        while (keep[keep.length - 1] < n - 1) {
          const a = keep[keep.length - 1]; let b = a + 1;
          for (let k = a + 2; k < n; k++) { let ok = true; for (let m = a + 1; m < k && ok; m++) ok = same(a, k, m, (pos[m] - pos[a]) / (pos[k] - pos[a] || 1)); if (!ok) break; b = k; }
          keep.push(b);
        }
        return keep;
      };
      const near = (A, B, C, t) => lim.every((l, k) => Math.abs(lerp(A[k], B[k], t) - C[k]) <= l);
      const cols = pick(xs.length, xs, (a, b, m, t) => flat.every(r => near(r[a], r[b], r[m], t)));
      const keep = pick(rows.length, ss, (a, b, m, t) => cols.every(j => near(flat[a][j], flat[b][j], flat[m][j], t)));
      rows = keep.map(i => cols.map(j => rows[i][j]));
    }
    this.rows(rows, cut, 0);
  }
  add(vs, tris, cut, tol) {
    if (cut) tris = slice(vs, tris, cut);
    for (const v of vs) v[4] = spread(v[4]);
    if (tol > 0) tris = simplify(vs, tris, tol, SURFACES[this.surface]);
    const map = new Map();
    for (const t of tris) for (const k of t) { if (!map.has(k)) { const v = vs[k]; map.set(k, this.vertex([v[0], v[1]], [v[2], v[3]], v[4])); } this.i.push(map.get(k)); }
  }
}

/** Blendet ein Netz entlang des Felds `cut.f` zwischen `lo` und `hi` ein. Schmale Übergänge bekommen eigene Kanten, damit
 *  ein harter Schnitt gerade bleibt, statt den Zacken des Rasters zu folgen. */
function slice(vs, tris, { f, lo, hi }) {
  const val = vs.map(v => f([v[0], v[1]]));
  for (const level of hi - lo < 1.5 ? [lo, hi] : []) {
    const cache = new Map(), out = [];
    const mid = (a, b) => { const k = a < b ? a * 1e6 + b : b * 1e6 + a; if (!cache.has(k)) { const t = (level - val[a]) / (val[b] - val[a]); cache.set(k, vs.length); vs.push(vs[a].map((x, i) => lerp(x, vs[b][i], t))); val.push(level); } return cache.get(k); };
    for (const t of tris) {
      const s = t.map(k => Math.sign(Math.abs(val[k] - level) < 1e-6 ? 0 : val[k] - level));
      if (!s.includes(1) || !s.includes(-1)) { out.push(t); continue; }
      const poly = []; t.forEach((a, k) => { const n = (k + 1) % 3; poly.push([a, s[k]]); if (s[k] * s[n] < 0) poly.push([mid(a, t[n]), 0]); });
      for (const sign of [1, -1]) { const p = poly.filter(x => x[1] * sign >= 0).map(x => x[0]); for (let k = 1; k + 1 < p.length; k++) out.push([p[0], p[k], p[k + 1]]); }
    }
    tris = out;
  }
  vs.forEach((v, i) => { v[4] *= smooth((val[i] - lo) / (hi - lo)); });
  return tris.filter(t => t.some(k => vs[k][4] > 0.001));
}

/** Entfernt Ecken, solange jede entfernte Ecke im neuen Netz höchstens `tol` abweicht: Lage und Textur in Metern × 0,04, Deckkraft × 0,16. */
function simplify(vs, tris, tol, surf) {
  const T = tris.map(t => t.slice()), pts = T.map(() => []), ring = vs.map(() => new Set());
  T.forEach((t, i) => t.forEach(k => ring[k].add(i)));
  const scale = [surf.repeat / 0.06, (surf.road[1] - surf.road[0]) ? 7 / (surf.road[1] - surf.road[0]) / 0.06 : 1, 1 / 0.16].map(x => x / tol), off = 0.04 * tol;
  const area = (a, b, c) => (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
  const shape = ([a, b, c]) => { const [x, y, z] = [vs[a], vs[b], vs[c]], l = Math.max((x[0] - y[0]) ** 2 + (x[1] - y[1]) ** 2, (y[0] - z[0]) ** 2 + (y[1] - z[1]) ** 2, (z[0] - x[0]) ** 2 + (z[1] - x[1]) ** 2); return Math.abs(area(x, y, z)) / l; };
  const near = k => { const n = new Map(); for (const i of ring[k]) for (const x of T[i]) if (x !== k) n.set(x, (n.get(x) || 0) + 1); return n; };
  /** Dreieck unter p oder -1, wenn dort die Abweichung zu groß ist */
  const fits = (p, list) => {
    let best = -1e9, at = -1, B = null;
    for (let n = 0; n < list.length; n++) {
      const [a, b, c] = list[n].map(k => vs[k]), d = area(a, b, c), u = area(p, b, c) / d, v = area(a, p, c) / d, w = 1 - u - v, m = Math.min(u, v, w);
      if (m > best) { best = m; at = n; B = [u, v, w]; if (m >= -1e-9) break; }
    }
    if (at < 0) return -1;
    const [a, b, c] = list[at].map(k => vs[k]);
    if (best < -1e-9) { // außerhalb: nächster Punkt des Dreiecks
      let q = null, dist = 1e9;
      for (const [x, y, k] of [[a, b, 0], [b, c, 1], [c, a, 2]]) { const e = [y[0] - x[0], y[1] - x[1]], t = clamp(((p[0] - x[0]) * e[0] + (p[1] - x[1]) * e[1]) / (e[0] * e[0] + e[1] * e[1]), 0, 1), l = Math.hypot(x[0] + e[0] * t - p[0], x[1] + e[1] * t - p[1]); if (l < dist) { dist = l; q = [0, 0, 0]; q[k] = 1 - t; q[(k + 1) % 3] = t; } }
      if (dist > off) return -1;
      B = q;
    }
    for (let k = 0; k < 3; k++) if (Math.abs(a[k + 2] * B[0] + b[k + 2] * B[1] + c[k + 2] * B[2] - p[k + 2]) * scale[k] > 1) return -1;
    return at;
  };
  for (let pass = 0, left = 1; pass < 12 && left; pass++) {
    left = 0;
    for (let v = 0; v < vs.length; v++) {
      if (!ring[v].size) continue;
      const around = near(v), border = [...around.values()].some(n => n === 1);
      const from = [...around.keys()].filter(u => !border || around.get(u) === 1).map(u => [u, Math.hypot(vs[u][0] - vs[v][0], vs[u][1] - vs[v][1])]).sort((a, b) => a[1] - b[1]);
      for (const [u] of from) {
        let shared = 0; const nu = near(u); for (const x of around.keys()) if (nu.has(x)) shared++;
        if (shared !== around.get(u)) continue;
        const keep = [], gone = [];
        for (const i of ring[v]) (T[i].includes(u) ? gone : keep).push(i);
        if (!keep.length) continue;
        const next = keep.map(i => T[i].map(k => k === v ? u : k));
        if (keep.some((i, n) => { const o = area(...T[i].map(k => vs[k])), a = area(...next[n].map(k => vs[k])); if (o * a <= 0 || Math.abs(a) < 1e-3) return true; const [x, y, z] = next[n].map(k => vs[k]), l = Math.max(Math.hypot(x[0] - y[0], x[1] - y[1]), Math.hypot(y[0] - z[0], y[1] - z[1]), Math.hypot(z[0] - x[0], z[1] - x[1])); return Math.abs(a) / l < 0.04; })) continue;
        // Keine spitzeren Dreiecke als nötig
        const worst = Math.min(...[...ring[v]].map(i => shape(T[i])));
        if (next.some(t => shape(t) < Math.min(0.12, worst * 0.9))) continue;
        const moved = [v, ...[...keep, ...gone].flatMap(i => pts[i])], to = [];
        if (!moved.every(p => { const n = fits(vs[p], next); to.push(n); return n >= 0; })) continue;
        keep.forEach((i, n) => { T[i] = next[n]; pts[i] = []; ring[u].add(i); });
        moved.forEach((p, n) => pts[keep[to[n]]].push(p));
        for (const i of gone) { for (const k of T[i]) ring[k].delete(i); T[i] = null; }
        ring[v].clear(); left++;
        break;
      }
    }
  }
  // Diagonalen tauschen, wo dadurch gleichmäßigere Dreiecke entstehen
  for (let pass = 0; pass < 3; pass++) for (let i = 0; i < T.length; i++) for (let k = 0; T[i] && k < 3; k++) {
    const [a, b, c] = [T[i][k], T[i][(k + 1) % 3], T[i][(k + 2) % 3]];
    let j = -1; for (const x of ring[a]) if (x !== i && ring[b].has(x)) j = x;
    if (j < 0) continue;
    const d = T[j].find(x => x !== a && x !== b), next = [[a, d, c], [d, b, c]], sign = Math.sign(area(vs[a], vs[b], vs[c]));
    if (next.some(t => area(...t.map(x => vs[x])) * sign <= 1e-4) || Math.min(...next.map(shape)) < Math.min(shape(T[i]), shape(T[j])) * 1.05) continue;
    const moved = [...pts[i], ...pts[j]], to = moved.map(p => fits(vs[p], next));
    // Auch die Mitte der alten Kante muss passen
    const mid = vs[a].map((x, n) => (x + vs[b][n]) / 2);
    if (to.includes(-1) || fits(mid, next) < 0) continue;
    for (const x of T[i]) ring[x].delete(i); for (const x of T[j]) ring[x].delete(j);
    T[i] = next[0]; T[j] = next[1]; pts[i] = moved.filter((_, n) => !to[n]); pts[j] = moved.filter((_, n) => to[n]);
    for (const x of T[i]) ring[x].add(i); for (const x of T[j]) ring[x].add(j);
  }
  return T.filter(Boolean);
}

/** Abschnitte eines Bands zwischen u0 und u1. Jeder blendet auf RAMP Metern ein und liegt dort über dem vorigen, der mit
 *  dem Ende des Übergangs aufhört. Die Übergänge laufen gerade quer, ausgefranst werden sie vom Rauschen im Shader. */
const RAMP = 3;
function cells(cfg, surf, seed, u0, u1) {
  const P = cfg.cell, at = j => (j + 0.4 * hash(j, seed, 5)) * P, out = [], mid = surf.road[0] + surf.road[1];
  for (let j = Math.floor(u0 / P) - 2; at(j) < u1; j++) {
    const a = at(j), end = at(j + 1) + RAMP;
    if (end < u0) continue;
    const shift = hash(j, seed, 6) * surf.repeat, turn = !surf.dirt && hash(j, seed, 7) < 0.5, flip = !surf.dirt && hash(j, seed, 8) < 0.5;
    out.push({ a, end, first: !out.length, uv: (u, v, rim) => [((turn ? -u : u) + shift) / surf.repeat, flip && !rim ? mid - v : v],
      on: u => clamp((u - a) / RAMP, 0, 1) });
  }
  return out;
}

/** Ausschnitt der Textur quer zur Fahrbahn. Asphalt behält seinen Maßstab und wird auf schmalen Straßen beschnitten statt
 *  gequetscht, sonst werden aus weichen Schlieren harte Rillen. Feldwege brauchen immer beide Fahrspuren. */
function window_(surf, width) {
  const [r0, r1] = surf.road, native = (r1 - r0) * surf.repeat, k = surf.dirt || width > native * 0.85 ? 1 : width / native;
  const mid = (r0 + r1) / 2, h = (r1 - r0) / 2 * k;
  return [mid - h, mid + h];
}
/** Querbänder: [Abstand vom linken Rand, Bildlage quer, Deckkraft]. `n` Spalten, damit jede Zeile gleich viele hat.
 *  Der Randstreifen liegt über der Fahrbahn und blendet nach innen aus. */
function crossBands(surf, half, n = Math.max(4, Math.ceil(2 * half / 0.6)), squeeze = false) {
  const full = 2 * half, w = surf.edge ? clamp(surf.edgeWidth, FADE, full * 0.3) : FADE;
  const width = surf.edge ? full - 2 * w : full, [v0, v1] = squeeze ? surf.road : window_(surf, width), inner = [];
  const v = x => surf.edge ? clamp(lerp(v0, v1, (x - w) / width), ...surf.road) : lerp(v0, v1, x / full);
  for (let k = 0; k <= n; k++) { const x = w + (full - 2 * w) * k / n; inner.push([x, v(x), 1]); }
  const soft0 = w > FADE + 0.05 ? [[FADE, v(FADE), 1]] : [];
  const base = [[0, v(0), 1], ...soft0, ...inner, ...soft0.map(() => [full - FADE, v(full - FADE), 1]), [full, v(full), 1]];
  if (!surf.edge) return [base];
  const [e0, e1] = surf.edge, soft = squeeze ? 1 : 0, rim = [[0, e0, 1], [FADE, lerp(e0, e1, FADE / w), 1], [w * 0.55, lerp(e0, e1, 0.55), 1], [w, e1, soft]];
  return [base, rim, rim.map(([x, v, a]) => [full - x, v, a]).reverse()];
}

const uvOf = (surf, along, across) => [along / surf.repeat, across];

/** Linienzug ohne Punkte, die fast auf der Geraden liegen */
const thin = pts => { const out = [pts[0]]; for (let i = 1; i + 1 < pts.length; i++) { const d = norm(sub(pts[i + 1], out[out.length - 1])), e = sub(pts[i], out[out.length - 1]); if (Math.abs(d[0] * e[1] - d[1] * e[0]) > 0.01) out.push(pts[i]); } out.push(pts[pts.length - 1]); return out; };
/** Vieleck mit weniger Ecken, höchstens `off` Meter daneben */
function coarse(poly, off) {
  const out = [poly[0]];
  for (let a = 0; a < poly.length - 1;) {
    let b = a + 1;
    for (let k = a + 2; k < poly.length; k++) { const d = norm(sub(poly[k], poly[a])); if (poly.slice(a + 1, k).some(q => Math.abs(d[0] * (q[1] - poly[a][1]) - d[1] * (q[0] - poly[a][0])) > off)) break; b = k; }
    out.push(poly[b]); a = b;
  }
  return out;
}
/** Zerlegt ein Vieleck in Dreiecke (Ohren abschneiden) */
function ears(poly) {
  const cross = (a, b, c) => (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]), ids = poly.map((_, i) => i), out = [];
  const sign = Math.sign(poly.reduce((s, p, i) => { const q = poly[(i + 1) % poly.length]; return s + p[0] * q[1] - q[0] * p[1]; }, 0));
  while (ids.length > 2) {
    const n = ids.length, k = ids.findIndex((_, i) => {
      const [x, y, z] = [ids[(i + n - 1) % n], ids[i], ids[(i + 1) % n]], [a, b, c] = [x, y, z].map(j => poly[j]);
      return cross(a, b, c) * sign > 1e-9 && !ids.some(j => j !== x && j !== y && j !== z && cross(a, b, poly[j]) * sign > 0 && cross(b, c, poly[j]) * sign > 0 && cross(c, a, poly[j]) * sign > 0);
    });
    if (k < 0) break;
    out.push([ids[(k + n - 1) % n], ids[k], ids[(k + 1) % n]]); ids.splice(k, 1);
  }
  return out;
}

function build(cfg, detail = cfg.detail) {
  const lay = layout(cfg), dist = rimField(lay.rims), { main, branch, corners, inside } = lay, M = main.path, meshes = [], seams = [];
  const wob = (q, seed) => (noise(q, 4, seed) - 0.5) * 3 * cfg.wobble;
  const edge = q => clamp(dist(q) / FADE, 0, 1);
  const stations = (a, b, step = 0.9) => { const n = Math.max(1, Math.ceil((b - a) / step)); return Array.from({ length: n + 1 }, (_, i) => lerp(a, b, i / n)); };
  // Tiefe innerhalb der Hauptstraße, vom Rand der Einmündung aus gezählt
  const depthMain = (q, side) => { const { s, lat } = M.project(q); return main.half(s, side) - side * lat; };
  // Schwächere Einmündung blendet in jeder stärkeren aus
  const under = (r, q, skip) => {
    let k = 1;
    for (const t of branch) {
      if (t.id >= r.id || t === skip) continue;
      const { s, lat } = t.path.project(q);
      if (s < 0 || s > t.path.len) continue;
      const h = t.half(s, lat), d = h - Math.abs(lat) + wob(q, 23);
      k *= 1 - smooth((d - h * 0.25) / Math.max(0.1, Math.min(cfg.blend, h * 0.7)));
    }
    return k;
  };
  const seedOf = r => 100 + (r.main ? 0 : (r.arm + 1) * 37);
  /** Band entlang einer Straße, dazu Streifen für Verbreiterungen. Diese sind am Fahrbahnrand ausgerichtet, damit weder
   *  Texturmaßstab noch Randstreifen sich mit der Breite ändern. */
  const ribbon = (r, surface, a, b, alpha, name, cut) => {
    // Ab hier liegt die Straße frei, davor bestimmen die Nachbarn die Deckkraft
    const plain = r.main ? -1e9 : Math.max(0, ...corners.map(c => c.r === r ? c.s : c.t === r ? c.st : 0)) + 0.5;
    if (b - a < 0.2) return;
    const surf = SURFACES[surface], mesh = new Mesh(surface, name), wide = new Mesh(surface, "Verbreiterung");
    const n = Math.max(4, Math.ceil(2 * Math.max(r.base(a), r.base(b)) / 0.75)), w = surf.edge ? surf.edgeWidth : 0;
    const list = cells(cfg, surf, seedOf(r), a, b);
    // Kreis: am Ende läuft wieder der erste Abschnitt ein, so gibt es keine Naht
    if (r.ring) { const c = list.find(c => c.a <= 0 && c.end > 0); list.push({ a: M.len - RAMP, end: M.len, uv: (u, v, rim) => c.uv(u - M.len, v, rim), on: u => clamp((u - M.len) / RAMP + 1, 0, 1) }); }
    for (const c of list) {
      for (const [from, to] of [[Math.max(a, c.a), Math.min(b, c.end, plain)], [Math.max(a, c.a, plain), Math.min(b, c.end)]]) {
      if (to - from < 0.05) continue;
      const st = [...new Set([...stations(from, Math.min(to, Math.max(from, c.a + RAMP)), 0.5), ...stations(Math.min(to, Math.max(from, c.a + RAMP)), to)])], bands = st.map(s => crossBands(surf, r.base(s), n)), on = (s, q) => c.first ? 1 : c.on(s, q);
      for (let k = 0; k < bands[0].length; k++) mesh.lattice(st.map((s, i) => bands[i][k].map(([x, v, m]) => {
        const q = r.path.side(s, r.base(s) - x);
        return [q, c.uv(s, v, k > 0), m * alpha(q, s) * on(s, q)];
      })), st, bands[0][k].map(x => x[0]), cut, detail);
      for (const side of [1, -1]) {
        let run = [];
        const flush = () => {
          if (run.length > 1) for (const k of surf.edge ? [0, side > 0 ? 1 : 2] : [0]) wide.lattice(run.map(s => {
            const h = r.base(s), x = r.ext(s, side), W = x + w + 0.6, B = crossBands(surf, h, n)[k], at = d => { // Bildlage im Abstand d vom Rand
              const o = side > 0 ? d : 2 * h - d; let i = 0; while (i + 2 < B.length && B[i + 1][0] < o) i++;
              const t = clamp((o - B[i][0]) / (B[i + 1][0] - B[i][0] || 1), 0, 1); return [lerp(B[i][1], B[i + 1][1], t), k ? (o < B[0][0] - 1e-6 || o > B[B.length - 1][0] + 1e-6 ? 0 : lerp(B[i][2], B[i + 1][2], t)) : 1]; };
            const cols = k ? [0, FADE, w * 0.55, w] : [0, FADE, ...Array.from({ length: 6 }, (_, j) => lerp(FADE, W - 0.6, (j + 1) / 6)), W];
            return cols.map(d => { const q = r.path.side(s, side * (h + x - d)), [v, m] = at(d); return [q, c.uv(s, v, k > 0), m * alpha(q, s) * on(s, q) * (k ? 1 : smooth((W - d) / 0.6)) * smooth(x / 0.15)]; });
          }), run, k ? [0, 1, 2, 3] : [0, 1, 2, 3, 4, 5, 6, 7, 8], cut, detail);
          run = [];
        };
        for (const s of st) { if (r.ext(s, side) > 0.01) run.push(s); else { if (run.length) run.push(s); flush(); } }
        flush();
      }
    } }
    meshes.push(mesh); if (wide.count) meshes.push(wide);
  };
  /** Belag folgt dem Rand der Rundung: Streifen parallel zum Rand, am Ansatz mit denselben UV wie das Band. */
  const sweep = (c, surface, alpha, cutOf) => {
    const { r, t } = c, surf = SURFACES[surface], half = r.half(c.s, c.side), full = 2 * r.base(c.s), mesh = new Mesh(surface, "Rundung");
    const lead = 3.5, pts = c.pts.slice(), startDir = r.path.at(c.s).d;
    // Über den Ansatz an der anderen Straße hinaus, dort läuft die Lage aus
    for (let x = 0.5; x <= lead + 0.01; x += 0.5) { const s = c.st + c.out * x; pts.push(t.path.side(s, c.other * t.half(s, c.other))); }
    const n = pts.length, inward = -c.side; // Fläche liegt zur Mitte der Einmündung hin
    const dirs = pts.map((_, i) => norm(sub(pts[Math.min(i + 1, n - 1)], pts[Math.max(i - 1, 0)])));
    dirs[0] = startDir.map(v => -v);
    // Laufrichtung ist zur Kreuzung hin, also gespiegelt zur Straßenrichtung
    const nrm = dirs.map(d => { const l = left(d); return [l[0] * -inward, l[1] * -inward]; });
    const cosA = clamp(dot(dirs[0], dirs[c.pts.length - 1]), -1, 1), bendA = Math.acos(cosA);
    const apex = c.R * (1 / Math.max(0.12, Math.cos(bendA / 2)) - 1);
    const deep = Math.min(apex + Math.max(half * 1.9, cfg.blend + cfg.mouthStart + 1), 45);
    const ref = Math.min(apex * 0.6, 2.5), along = [0];
    for (let i = 1; i < n; i++) along.push(along[i - 1] + len(sub(add(pts[i], nrm[i], ref), add(pts[i - 1], nrm[i - 1], ref))));
    const whole = along[n - 1], tail = along[c.pts.length - 1];
    const own = q => { const { s, lat } = r.path.project(q), h = r.half(s, c.side), d = h - c.side * lat + wob(q, 31) * 0.5; return 1 - smooth((d - h * 0.3) / (h * 1.1)); };
    // Jenseits der anderen Straße hat die Rundung nichts verloren: Tiefe nur von ihrem eigenen Rand aus zählen
    const beyond = q => {
      if (t.main) return 1;
      const { s, lat } = t.path.project(q), h = t.half(s, c.other), d = h - c.other * lat + wob(q, 23);
      return 1 - smooth((d - h * 0.25) / Math.max(0.1, Math.min(cfg.blend, h * 0.7)));
    };
    // Streifen k nutzt nur die Fahrbahn der Textur ohne deren Ränder, sonst liefe ein Randstreifen quer durch die Fläche
    const w = surf.edge ? clamp(surf.edgeWidth, FADE, full * 0.3) : 0, lo = Math.max(w, full * 0.04), hi = full - lo, step = (hi - lo) * 0.75, lap = (hi - lo) * 0.25;
    const paved = !surf.dirt && !(cfg.flow === "auto" ? c.R >= 14 : cfg.flow === "curve"), count = paved ? 1 : Math.max(1, Math.ceil((deep - hi) / step) + 1), [v0, v1] = window_(surf, full - 2 * w);
    const across = d => { // vom Rand nach innen, auf derselben Seite wie beim Band
      const at = c.side > 0 ? d : full - d;
      return clamp(lerp(v0, v1, (at - w) / (full - 2 * w)), ...surf.road);
    };
    // Zum Ende hin schmaler werden statt stumpf aufzuhören
    const taper = cfg.blend + cfg.mouthStart, shift = i => taper * smooth((along[i] - tail + 3) / (whole - tail + 3));
    // Wo die Querlinien zusammenlaufen, wäre die Textur gestaucht
    const squash = (i, d) => { const k = Math.min(i, n - 2), a = len(sub(pts[k + 1], pts[k])), b = dot(sub(add(pts[k + 1], nrm[k + 1], d), add(pts[k], nrm[k], d)), dirs[k]); return i < 2 ? 1 : smooth((b / a - 0.4) / 0.3); };
    // Ausklang entlang des Rands der anderen Straße, gilt für jeden Streifen
    const cover = (q, i) => {
      const a = edge(q) * beyond(q) * alpha(q, shift(i));
      if (a < 0.002 || !inside(q)) return 0; // schmale Einmündung: die Fläche reicht sonst über den Rand gegenüber
      return along[i] > tail + 1 ? a * (1 - smooth((along[i] - tail - 1) / (whole - tail - 1))) : a;
    };
    const cut = cutOf && cutOf(), m = Math.max(3, Math.ceil(deep / 0.75));
    // Asphalt: neben dem Band der Einmündung weitere gerade Bahnen in ihrer Richtung, jede im Maßstab der Textur. Auch sie
    // bestehen aus zufälligen Abschnitten, je Bahn andere: gleiche Stellen liegen so nie nebeneinander
    if (paved) {
      const [r0, r1] = surf.road, W = (r1 - r0) * surf.repeat * 0.92, soft = Math.min(1.8, W * 0.24), pitch = W - 2 * soft;
      const grid = pts.map((p, i) => Array.from({ length: m + 1 }, (_, j) => {
        const q = add(p, nrm[i], deep * j / m), at = r.path.project(q), ramp = smooth(along[i] / 6);
        return { q, s: at.s, out: c.side * at.lat - (half - w * ramp), ramp, a: cover(q, i) * squash(i, deep * j / m) };
      }));
      const all = grid.flat().filter(g => g.a > 0), far = Math.max(...all.map(g => g.out)), s0 = Math.min(...all.map(g => g.s)), s1 = Math.max(...all.map(g => g.s));
      for (let k = 0; k * pitch < far + soft; k++) {
        const over = (k + 1) * pitch + soft + 1.6; // ab hier liegt die nächste Bahn voll darüber
        for (const cell of cells(cfg, surf, seedOf(r) + 11 * (k + 1) + (c.side > 0 ? 5 : 0), s0, s1)) mesh.rows(grid.map(row => row.map(g => {
          const x = g.out - k * pitch, lead = k ? soft : Math.max(0.05, soft * g.ramp);
          const a = g.s < cell.a || g.s > cell.end || g.out > over ? 0 : g.a * smooth((x + lead + (k ? (noise(g.q, 2.6, k + 40) - 0.5) * 1.4 : 0)) / lead) * (cell.first ? 1 : cell.on(g.s, g.q));
          return [g.q, cell.uv(g.s, r0 + (r1 - r0) * clamp(0.04 + 0.92 * (x + soft) / W, 0, 1)), a];
        })), cut, detail);
      }
    }
    const band = Math.min(deep, Math.max(cfg.rimDepth, w));
    const strip = (cols, k, fadeIn, rim) => {
      const u = along.map(x => c.s - x), seed = seedOf(r) + 7 * k;
      const grid = pts.map((p, i) => cols.map(([d, v, m = 1]) => {
        const q = add(p, nrm[i], d);
        let a = m * cover(q, i); if (a) a *= squash(i, d) * own(q);
        if (paved) a *= 1 - smooth((d + wob(q, 61) * 0.6 - band * 0.25) / (band * 0.75));
        if (fadeIn != null) a *= smooth((d - fadeIn) / lap);
        return [q, v, a];
      }));
      for (const cell of cells(cfg, surf, seed, u[n - 1], u[0])) mesh.rows(grid.map((row, i) => row.map(([q, v, a]) => {
        const on = !a || u[i] < cell.a || u[i] > cell.end ? 0 : cell.first ? 1 : cell.on(u[i], q);
        return [q, cell.uv(u[i], v, rim), a * on];
      })), cut, detail);
    };
    const columns = (a, b, k) => { const m = Math.max(2, Math.ceil((b - a) / 0.75)); return Array.from({ length: m + 1 }, (_, j) => { const d = lerp(a, b, j / m); return [d, across(d - k * step)]; }); };
    strip([[0, across(0)], ...columns(FADE, paved ? band : Math.min(deep, hi), 0)], 0);
    if (surf.edge) { const [e0, e1] = surf.edge; strip([[0, e0], [FADE, lerp(e0, e1, FADE / w)], [w * 0.55, lerp(e0, e1, 0.55)], [w, e1, 0]], 0, null, true); }
    for (let k = 1; k < count; k++) strip(columns(k * step + lo, Math.min(deep, k * step + hi), k), k, k * step + lo);
    meshes.push(mesh);
  };

  /** Beginn des eigenen Belags einer Zufahrt: `cut` Meter vor der Kreuzung (negativ: erst in der Hauptstraße), über `soft`
   *  Meter verteilt. 0 ist ein Schnitt wie mit der Säge. */
  const own = a => { const soft = Math.max(a.soft, 0.05); return { lo: a.cut - soft / 2, hi: a.cut + soft / 2, rough: Math.min(1, soft / 2) }; };
  const coreSurface = cfg.core >= 0 ? cfg.core : main.surface, solid = q => edge(q), oldAt = new Map();
  // 0. Unterlage je Rundung: eine schlichte Fläche, damit zwischen zwei auslaufenden Lagen kein Gras durchscheint
  for (const c of corners) {
    const surface = c.t.main || cfg.core >= 0 ? coreSurface : c.t.surface, surf = SURFACES[surface], mesh = new Mesh(surface, "Unterlage");
    const poly = c.poly.map((q, i) => { if (i >= c.pts.length) return q; const d = norm(sub(c.pts[Math.min(i + 1, c.pts.length - 1)], c.pts[Math.max(i - 1, 0)])); return add(q, left(d), c.side * 0.35); });
    const o = c.t.path.at(c.st), local = poly.map(q => { const e = sub(q, o.p); return [dot(e, o.d), dot(e, left(o.d))]; }), lat = local.map(q => q[1]), mid = (Math.min(...lat) + Math.max(...lat)) / 2;
    const span = Math.max((surf.road[1] - surf.road[0]) * surf.repeat, Math.max(...lat) - Math.min(...lat)) / (surf.road[1] - surf.road[0]) / 0.9;
    const flat = coarse(poly, 0.12), vs = flat.map(q => { const e = sub(q, o.p); return [...q, dot(e, o.d) / surf.repeat, (surf.road[0] + surf.road[1]) / 2 + (dot(e, left(o.d)) - mid) / span, 1]; });
    mesh.add(vs, ears(flat), null, 0);
    meshes.push(mesh);
  }
  // 1. Hauptstraße
  const ends = main.ring ? [] : main.ends.map((a, k) => {
    const dir = k ? 1 : -1, reach = Math.max(3, ...corners.filter(c => c.t.main).map(c => (c.st - lay.centre) * dir)), surface = k && main.second != null ? main.second : main.surface;
    return { a, dir, reach, surface, on: surface !== coreSurface || cfg.core >= 0 && a.seam, ...own(a) };
  });
  const [endA, endB] = ends, stop = e => e?.on ? Math.min(M.len, Math.max(0, lay.centre + e.dir * (e.reach + e.hi + 2))) : null;
  ribbon(main, coreSurface, stop(endA) ?? 0, stop(endB) ?? M.len, solid, "Hauptstraße");
  for (const e of ends) if (e.on) {
    const f = q => { const { s } = M.project(q); return (s - lay.centre) * e.dir - e.reach + wob(q, 41) * e.rough; }, at = lay.centre + e.dir * Math.max(0, e.reach + e.lo - 2);
    ribbon(main, e.surface, e.dir > 0 ? at : 0, e.dir > 0 ? M.len : at, solid, "Hauptstraße 2", { f, lo: e.lo, hi: e.hi });
    if (e.a.seam) { const s = lay.centre + e.dir * (e.reach + e.a.cut), h = [1, -1].map(x => x * (main.half(s, x) - 0.05)); if (s > 1 && s < M.len - 1) seams.push([M.side(s, h[0]), M.side(s, 0), M.side(s, h[1])]); }
  }
  // 2. Einmündungen, stärkste zuerst
  for (const r of branch) {
    const a = r.a, full = 2 * main.base(M.project(r.path.at(0).p).s), e = own(a);
    // Zählt vom Rand der Hauptstraße nach außen; weiter draußen quer zur Einmündung statt entlang der Hauptstraße
    let rim = 0; while (rim < 40 && depthMain(r.path.at(rim).p, r.side) > 0) rim += 0.1;
    const far = smooth((a.cut - 2) / 5), away = q => { const d = -depthMain(q, r.side); return far ? lerp(d, r.path.project(q).s - rim, far) : d; };
    r.away = away;
    const hi = Math.max(e.hi, -full * 0.25), lo = Math.min(hi - 0.05, Math.max(e.lo, -full * 0.8));
    const split = hi > -0.3 && (r.surface !== coreSurface || a.seam), lays = [];
    const mouth = { lo: -Math.min(cfg.mouthStart + cfg.blend, full * 0.8), hi: -Math.min(cfg.mouthStart, full * 0.25), wob: 1 };
    if (split) lays.push([coreSurface, mouth, "Anschluss", Math.min(r.path.len, rim + Math.max(0, hi) + Math.max(r.half(0, 1), 4) + 3)], [r.surface, { lo, hi, wob: e.rough }, "Einmündung", r.path.len]);
    else lays.push([r.surface, r.surface === coreSurface ? mouth : { lo, hi, wob: e.rough }, "Einmündung", r.path.len]);
    if (a.seam && a.cut > -full * 0.8) {
      const line = []; let part = [];
      for (let lat = -r.half(0, 1) - 25; lat <= r.half(0, 1) + 25; lat += 0.4) {
        let x = -30, y = 60; for (let k = 0; k < 22; k++) { const m = (x + y) / 2; if (away(r.path.side(m, lat)) < a.cut) x = m; else y = m; }
        const q = r.path.side(x, lat); if (inside(q) && Math.abs(away(q) - a.cut) < 0.05 && under(r, q) > 0.5) part.push(q); else if (part.length) { line.push(part); part = []; }
      }
      if (part.length) line.push(part);
      seams.push(...line.filter(p => p.length > 2));
    }
    // Bei stumpfen Winkeln beginnt der Rand schon jenseits der Achse der Hauptstraße
    const first = Math.min(0, ...corners.map(c => c.r === r ? c.s : c.t === r ? c.st : 0));
    for (const [surface, cut, name, end] of lays) {
      const field = shift => q => (cut === mouth ? -depthMain(q, r.side) : away(q)) - shift + wob(q, 11) * -cut.wob, soft = (q, shift) => smooth((field(shift)(q) - cut.lo) / (cut.hi - cut.lo));
      const hard = cut.hi - cut.lo < 1.5; // schmale Übergänge schneidet das Netz selbst
      ribbon(r, surface, first, end, q => edge(q) * under(r, q) * (hard ? 1 : soft(q, 0)), name, hard ? { f: field(0), lo: cut.lo, hi: cut.hi } : null);
      for (const c of corners) if (c.r === r) sweep(c, surface, (q, shift) => under(r, q, c.t) * (hard ? 1 : soft(q, cut.hi < 0 ? shift : 0)), hard ? () => ({ f: field(0), lo: cut.lo, hi: cut.hi }) : null);
    }
  }
  const extra = repairs(cfg, lay, ends, detail, seams);
  return { ...lay, meshes, ...extra, marks: markings(cfg, lay) };
}

/** Ausbesserungen: aufgesetzte Asphaltflicken mit oder ohne Bitumenfuge, Risse, dazu die Fugen an Belagswechseln. */
function repairs(cfg, lay, ends, detail, seams) {
  const { main, branch, corners } = lay, fills = [], decals = {}, taken = [];
  const put = (tex, q, uv) => (decals[tex] ||= []).push(...q, ...uv);
  // Bitumenfuge aus damageRoadDecal: Streifen, der sich in Längsrichtung wiederholt
  const seam = (pts, w = 0.16) => {
    let u = hash(pts.length, Math.round(pts[0][0] * 10), 3);
    const at = i => { const d = norm(sub(pts[Math.min(i + 1, pts.length - 1)], pts[Math.max(i - 1, 0)])); return [add(pts[i], left(d), w / 2), add(pts[i], left(d), -w / 2)]; };
    for (let i = 0; i + 1 < pts.length; i++) {
      const [a, b] = at(i), [c, d] = at(i + 1), v = u + len(sub(pts[i + 1], pts[i])) / 5, y0 = 0.153, y1 = 0.187;
      for (const [q, t] of [[a, [u, y0]], [b, [u, y1]], [d, [v, y1]], [a, [u, y0]], [d, [v, y1]], [c, [v, y0]]]) put("damage", q, t);
      u = v;
    }
  };
  for (const p of seams) seam(thin(p));
  const rnd = (() => { let k = 0; return (a, b) => a + (b - a) * hash(k++, cfg.repairSeed, 991); })();
  for (const r of lay.roads) {
    const surf = SURFACES[r.surface];
    if (surf.dirt) continue;
    const start = r.main ? 1 : Math.max(main.half(0, 1) + 1, ...corners.filter(c => c.r === r).map(c => Math.min(c.s, 14))), stop = r.path.len - 1;
    // Frisch gebauter Belag hat keine Flicken
    const old = s => cfg.core < 0 || (r.main ? !main.ring && ends.some(e => (s - lay.centre) * e.dir - e.reach > e.a.cut + e.a.soft / 2) : r.away(r.path.at(s).p) > r.a.cut + r.a.soft / 2);
    const surfaceAt = s => r.main && r.second != null && s > lay.centre ? r.second : r.surface;
    const place = (w, l, s, lat) => { // frei, auf der Fahrbahn und nicht über einem Belagswechsel
      const a = s - l / 2, b = s + l / 2;
      if (a < start || b > stop || !old(a) || !old(b) || taken.some(t => t.r === r && Math.abs(t.s - s) < (t.l + l) / 2 + 0.6 && Math.abs(t.lat - lat) < (t.w + w) / 2 + 0.3)) return false;
      if ([a, s, b].some(x => lat + w / 2 > r.half(x, 1) - 0.2 || lat - w / 2 < -r.half(x, -1) + 0.2) || SURFACES[surfaceAt(s)].dirt) return false;
      taken.push({ r, s, lat, w, l }); return true;
    };
    const metres = Math.max(0, stop - start), count = Math.round(cfg.repairs * metres / 9);
    for (let k = 0, done = 0; k < count * 6 && done < count; k++) {
      const kind = rnd(0, 1), h = r.base(0), s = rnd(start, stop), size = cfg.repairSize;
      // Wie auf deutschen Landstraßen: Rechteck in der Rollspur, Streifen am Fahrbahnrand, halbe Fahrbahn. Immer parallel zur Straße
      const lane = (rnd(0, 1) < 0.5 ? -1 : 1) * h / 2;
      const [w, l, lat] = kind < 0.55 ? [rnd(1, 1.8) * size, rnd(2, 5.5) * size, lane + rnd(-0.5, 0.5)] : kind < 0.8 ? [rnd(0.7, 1.2) * size, rnd(6, 16) * size, Math.sign(lane) * (h - 0.45 - 0.6 * size)] : [h - 0.55, rnd(2.5, 7) * size, lane];
      const pick = rnd(0, 1), tar = rnd(0, 1) < cfg.repairSeam, off = rnd(0, 16), worn = rnd(0, 1) * cfg.repairWear;
      if (!place(w, l, s, lat)) continue;
      done++;
      const options = (worn > 0.35 ? REPAIR.old : REPAIR.fresh).filter(i => i !== surfaceAt(s)), surface = options[Math.floor(pick * options.length)], f = SURFACES[surface], mesh = new Mesh(surface, "Ausbesserung");
      const n = Math.max(1, Math.ceil(l / 1.5)), mid = (f.road[0] + f.road[1]) / 2, dv = Math.min(0.42 * (f.road[1] - f.road[0]), w / 2 / f.repeat);
      const at = (x, y) => r.path.side(s + l * (x - 0.5), lat + y * w / 2);
      // Alte Flicken sind im Ton näher an der Straße und am Rand ausgefranst; mit Fuge ist der Rand geschlossen
      const fray = tar ? 0.02 : 0.04 + 0.12 * worn, inner = 1 - 0.1 * worn, long = [0, fray / l, ...Array.from({ length: n - 1 }, (_, i) => (i + 1) / n), 1 - fray / l, 1], wide = [-1, -1 + 2 * fray / w, 1 - 2 * fray / w, 1];
      mesh.lattice(long.map((x, i) => wide.map((y, j) => [at(x, y), [(off + l * x) / f.repeat, mid + y * dv], tar ? inner : i % (long.length - 1) && j % 3 ? inner : 0])), long, wide, null, detail);
      fills.push(mesh);
      if (tar) { const side = y => thin(Array.from({ length: n + 1 }, (_, i) => at(i / n, y))); seam(side(1), 0.09); seam(side(-1), 0.09); for (const x of [0, 1]) seam([at(x, 1), at(x, -1)], 0.09); }
    }
    // Risse: Ausschnitt mit Netzrissen aus roadDecals
    for (let k = 0, n = Math.round(cfg.cracks * metres / 6); k < n; k++) {
      const l = rnd(2, 5), w = l * 0.45, s = rnd(start, stop), h = r.base(s), lat = rnd(-1, 1) * Math.max(0, h - w / 2 - 0.3), u = rnd(0, 0.5), v = rnd(0, 0.25), back = rnd(0, 1) < 0.5 ? 1 : -1;
      if (s - l / 2 < start || s + l / 2 > stop || !old(s - l / 2) || !old(s + l / 2) || SURFACES[surfaceAt(s)].dirt) continue;
      const c = (x, y) => [r.path.side(s + x * l / 2 * back, lat + y * w / 2), [u + 0.25 + x * 0.25, 0.5 + v + 0.125 + y * 0.115]];
      for (const [x, y] of [[-1, 1], [-1, -1], [1, -1], [-1, 1], [1, -1], [1, 1]]) put("cracks", ...c(x, y));
    }
  }
  return { fills, decals };
}

/** Linien als Vielecke [x, y] (Dreiecke). */
function markings(cfg, lay) {
  const tri = [], quad = (a, b, c, d) => tri.push(a, b, c, a, c, d);
  if (!cfg.lines) return tri;
  const { main, branch, corners } = lay, M = main.path;
  const band = (pts, w) => { for (let i = 0; i + 1 < pts.length; i++) {
    const at = k => { const d = norm(sub(pts[Math.min(k + 1, pts.length - 1)], pts[Math.max(k - 1, 0)])); return [add(pts[k], left(d), w / 2), add(pts[k], left(d), -w / 2)]; };
    const [a, b] = at(i), [c, d] = at(i + 1); quad(a, b, d, c); } };
  const along = (r, a, b, lat, w, dash) => {
    const seg = (x, y) => { const n = Math.max(1, Math.ceil((y - x) / 0.8)); band(Array.from({ length: n + 1 }, (_, i) => { const s = lerp(x, y, i / n); return r.path.side(s, typeof lat === "function" ? lat(s) : lat); }), w); };
    if (!dash) return seg(a, b);
    for (let s = a; s + dash[0] <= b + 0.01; s += dash[0] + dash[1]) seg(s, s + dash[0]);
  };
  // Maße nach RMS-1: Leitlinie 1:2, Warnlinie 2:1, unterbrochene Fahrbahnbegrenzung als Breitstrich 1:1
  const W = cfg.lineWidth, dash = [cfg.dash, cfg.gap], warn = [cfg.dash, cfg.dash / 2], inset = 0.25, broad = Math.max(0.25, W * 2);
  const arm = r => r.a, hasEdge = r => r.lines === "rand";
  const inner = (pts, side) => pts.map((p, i) => { const d = norm(sub(pts[Math.min(i + 1, pts.length - 1)], pts[Math.max(i - 1, 0)])); return add(p, left(d), side * inset); });
  // Wo Erde auf der Straße liegt, ist keine Markierung zu sehen
  const dirty = r => r.a && SURFACES[r.surface].dirt && !(r.apron > 0 && r.surface !== main.surface), hidden = [];
  for (const r of branch) if (dirty(r) && r.corner[1] && r.corner[-1]) hidden.push({ r: main, side: r.side, a: r.corner[-r.plus].st - 0.8, b: r.corner[r.plus].st + 0.8 });
  for (const c of corners) if (!c.t.main && dirty(c.r)) hidden.push({ r: c.t, side: c.other, a: -9, b: c.st + 0.8 });
  const visible = (r, side, a, b) => {
    let parts = [[a, b]];
    for (const h of hidden) if (h.r === r && h.side === side) for (const o of r.ring ? [-M.len, 0, M.len] : [0]) parts = parts.flatMap(([x, y]) => [[x, Math.min(y, h.a + o)], [Math.max(x, h.b + o), y]]).filter(([x, y]) => y - x > 0.3);
    return parts;
  };
  for (const c of corners) if (hasEdge(c.r) && hasEdge(c.t)) band(inner(c.pts, c.side), W);
  for (const e of lay.edges) if (hasEdge(e.r)) for (const [a, b] of visible(e.r, e.side, e.a, e.b)) along(e.r, a, b, s => e.side * (e.r.half(s, e.side) - inset), W);
  // Abbiegestreifen: gemeinsame Beschreibung für beide Enden der Hauptstraße und jede Einmündung. `d` zählt von der Kreuzung weg
  const turns = main.ring ? [] : [
    ...main.ends.map((a, k) => ({ r: main, a, other: main.ends[1 - k], dir: k ? 1 : -1, origin: lay.centre })),
    ...branch.map(r => ({ r, a: r.a, other: null, dir: 1, origin: 0 })),
  ].map(t => {
    const side = t.dir * lay.hand, at = t.r === main ? main.turn[side] : 0, { len: l, taper } = lay.lane(t.a);
    const out = { ...t, side, left: t.a.left, right: t.a.right && at != null, turnAt: at, open: lay.d0 + l, end: lay.d0 + l + taper };
    if (t.r === main) out.near = (t.dir < 0 ? Math.min : Math.max)(...[t.origin, ...corners.filter(c => c.t.main && c.other === side && (c.r.s0 - lay.centre) * 0 === 0).map(c => c.st)]);
    return out;
  });
  // Unterbrochener Breitstrich über Einmündungen, innen bündig mit der Randlinie. Beginnt erst, wo die Rundung ihn freigibt
  if (hasEdge(main) && cfg.guide) for (const side of [1, -1]) for (let [a, b] of lay.gaps[side]) {
    if (b < a) b += M.len;
    const room = s => { const c = corners.find(c => c.t.main && c.other === side && Math.abs(((c.st - s) % M.len + M.len * 1.5) % M.len - M.len / 2) < 0.1); return c && hasEdge(c.r) ? Math.sqrt(1.4 * c.R) : 0.75; };
    // Neben einem Rechtsabbiegestreifen schließt der Strich an dessen Leitlinie an
    const joins = [turns.some(t => t.right && t.side === side && t.dir < 0 && Math.abs(t.near - a) < 0.1), turns.some(t => t.right && t.side === side && t.dir > 0 && Math.abs(t.near - b) < 0.1)];
    const x0 = joins[0] ? a : a + room(a), x1 = joins[1] ? b : b - room(b), n = Math.max(1, Math.round((x1 - x0 + 1.5) / 3)), l = (x1 - x0) / (2 * n - 1);
    for (let k = 0; k < n; k++) for (const [x, y] of visible(main, side, x0 + 2 * k * l, x0 + (2 * k + 1) * l)) if (y - x > l * 0.6) along(main, x, y, s => side * (main.base(s) + main.median(s) / 2 - inset - W / 2 + broad / 2), broad);
  }
  // Mitte der Hauptstraße
  const zebra = (r, s0, out) => { // Striche und Lücken je 0,50 m
    const h = r.half(s0), n = Math.max(2, Math.floor(2 * h - 0.3));
    for (let k = 0; k < n; k++) along(r, Math.min(s0, s0 + out * 3), Math.max(s0, s0 + out * 3), k - (n - 1) / 2, 0.5);
  };
  const reach = Math.max(4, ...corners.filter(c => c.t.main).map(c => Math.abs(c.st - lay.centre)));
  if (!main.ring) {
    const zs = main.ends.map((a, k) => a.zebra ? [lay.centre + (k ? 1 : -1) * (reach + 1.5), k ? 1 : -1] : null);
    zs.forEach(z => z && zebra(main, z[0], z[1]));
    const from = zs[0] ? zs[0][0] - 3.5 : null, to = zs[1] ? zs[1][0] + 3.5 : null;
    if (main.lines !== "keine") {
      // Wo die Fahrbahn für Linksabbieger aufgeht, ersetzen deren Linien die Mittellinie
      const open = turns.slice(0, 2).map(t => t.left ? t.end : t.other.left ? lay.d0 + cfg.taper : 0), wide = open.some(x => x > 0);
      const axis = (a, b) => { if (!wide) along(main, a, b, 0, W, dash); else { along(main, a, Math.min(b, lay.centre - open[0]), 0, W, dash); along(main, Math.max(a, lay.centre + open[1]), b, 0, W, dash); } };
      if (from != null) axis(0, from);
      axis(from != null ? zs[0][0] + 0.5 : 0, to != null ? zs[1][0] - 0.5 : M.len);
      if (to != null) axis(to, M.len);
    }
  }
  for (const r of branch) {
    const a = arm(r), h1 = r.half(0, 1), h2 = r.half(0, -1), own = a.oneLane ? [-1, 1] : cfg.leftHand ? [-1, 0] : [0, 1];
    // Abstand von der Hauptstraße und von stärkeren Einmündungen, geprüft an den genannten Stellen quer
    const free = (at, gap) => {
      const ok = x => at.every(k => {
        const q = r.path.side(x, k > 0 ? k * h1 : k * h2), m = M.project(q);
        return r.side * m.lat > main.half(m.s, r.side) + gap && branch.every(t => { if (t.id >= r.id) return true; const p = t.path.project(q); return p.s < 0 || Math.abs(p.lat) > t.half(p.s, p.lat) + gap * 0.3; });
      });
      let s = 0; while (s < r.path.len - 5 && !ok(s)) s += 0.25; return s;
    };
    const corner = Math.max(free([-1, 0, 1], 0.3), ...corners.filter(c => c.r === r || c.t === r).map(c => c.r === r ? c.s : c.st));
    // Eine Wartelinie braucht es nur, wenn der Rand der Hauptstraße nicht schon unterbrochen markiert ist (RMS-1 4.7.1)
    const control = a.control === "auto" ? (hasEdge(main) && cfg.guide || dirty(r) ? "keine" : "warte") : a.control;
    let stop = free(own.map(k => k * 0.9).concat(0), 1), axis = free([0], 1.2);
    if (a.zebra) { zebra(r, corner + 0.5, 1); stop = axis = corner + 4.5; }
    const rim = hasEdge(r) ? inset + W : 0.15, mid = r.median(stop) / 2, lo = own[0] ? rim - r.half(stop, -1) : W - mid, hi = own[1] ? r.half(stop, 1) - rim : mid - W;
    if (control === "halt") along(r, stop, stop + 0.5, (lo + hi) / 2, hi - lo);
    if (control === "warte") { const n = Math.max(1, Math.floor((hi - lo + 0.25) / 0.75)), x0 = (lo + hi) / 2 - (n * 0.75 - 0.25) / 2; for (let k = 0; k < n; k++) along(r, stop, stop + 0.5, x0 + 0.25 + k * 0.75, 0.5); }
    if (r.lines === "keine" || a.oneLane) continue;
    // Vor dem Knoten Warnlinie, davor Leitlinie. Vom Knoten aus gezählt, damit der erste Strich dort sitzt
    const from = control === "keine" ? axis : Math.min(stop, axis);
    const t = turns.find(t => t.r === r);
    if (t) t.start = Math.max(stop + (control === "keine" ? 0 : 0.5), 0);
    if (t?.left) { along(r, t.end, r.path.len, 0, W, dash); continue; }
    const n = 3, end = from + n * (warn[0] + warn[1]);
    along(r, from, end, 0, W, warn);
    along(r, end + cfg.gap - warn[1], r.path.len, 0, W, dash);
  }
  for (const t of turns) turnLanes(cfg, lay, t, { tri, along, visible, W });
  return tri;
}

/** Linien, Pfeile und Sperrfläche einer Zufahrt mit Abbiegestreifen. */
function turnLanes(cfg, lay, t, { tri, along, visible, W }) {
  const { main, branch, corners } = lay, { r, dir, side, origin } = t, broad = Math.max(0.25, W * 2), block = [1.5, 1.5];
  if (r.lines === "keine" || t.a.oneLane) return;
  const S = d => origin + dir * d, span = (a, b, lat, w, dash) => { if (b > a) { const [x, y] = [S(a), S(b)].sort((p, q) => p - q); along(r, x, y, lat, w, dash); } };
  const mid = s => r.median(s) / 2, base = r.base(S(20));
  // Beginn: hinter der letzten Einmündung bzw. an der Haltlinie
  const start = r === main ? Math.max(4, ...branch.map(b => (b.s0 - origin) * dir + b.half(0, 1) + 1.5)) : t.start ?? 6;
  const first = r === main ? Math.max(start, ...corners.filter(c => c.t.main).map(c => Math.min((c.st - origin) * dir, start + 8))) : start;
  if (t.left) {
    span(start, t.end, s => -side * mid(s), W);                       // zum Gegenverkehr
    span(start, t.open, s => side * mid(s), broad, block);            // zur durchgehenden Spur
    span(t.open, t.end, s => side * mid(s), W);
    hatch(t.open, t.end);
  } else if (t.other?.left) {
    const end = lay.d0 + cfg.taper;
    span(start, end, s => side * mid(s), W); span(start, end, s => -side * mid(s), W);
    hatch(start, end);
  }
  function hatch(a, b) { // Schrägstriche 0,50 m, zur Kreuzung hin geneigt
    for (let d = a + 1; d < b; d += 2) {
      const half = d => mid(S(d)) - W / 2, h = half(d); if (h < 0.2) continue;
      const p = (d, k) => r.path.side(S(d), side * k * half(d)), q = [p(d - h, -1), p(d - h + 0.7, -1), p(d + h + 0.7, 1), p(d + h, 1)];
      if (d - h > a - 0.5 && d + h + 0.7 < b) tri.push(q[0], q[1], q[2], q[0], q[2], q[3]);
    }
  }
  if (t.right) {
    const from = r === main ? (t.near - origin) * dir : start, lat = s => side * (r.base(s) + mid(s) - 0.25 - W / 2 + broad / 2);
    span(from + (r === main ? 1.5 : 0), t.end - 2, lat, broad, block);
  }
  if (!t.left && !t.right || !cfg.arrows) return;
  // Pfeile: innen = Linksabbieger, außen = Rechtsabbieger, dazwischen alles Übrige
  const has = k => r === main ? branch.some(b => b.side === k) : true, ahead = r === main || branch.some(b => b !== r && b.side !== r.side && Math.abs(b.s0 - r.s0) < 12);
  const lanes = [[s => side * (mid(s) + base / 2 - 0.05), [ahead, !t.left && has(-side) || r !== main && !t.left, !t.right && has(side)]]];
  if (t.left) lanes.push([() => 0, [false, true, false]]);
  if (t.right) lanes.push([s => side * (r.base(s) + mid(s) + cfg.laneWidth / 2 - 0.1), [false, false, true]]);
  for (const [lat, kinds] of lanes) for (const d of t.open - first > 18 ? [first + 3, first + 3 + Math.min(18, t.open - first - 9)] : [first + 2]) arrow(d, lat, kinds);
  /** Pfeil von 5 m Länge nach Zeichen 297: gebogener Schaft, langgezogene Spitze. `side` liegt in Fahrtrichtung rechts (bei
   *  Linksverkehr links). */
  function arrow(d, lat, [ahead, inner, outer]) {
    const p = (f, x) => r.path.side(S(d + 5 - f), lat(S(d + 5 - f)) + side * x), T = (...q) => { for (let k = 1; k + 1 < q.length; k++) tri.push(p(...q[0]), p(...q[k]), p(...q[k + 1])); };
    const w = 0.1, bend = ahead ? 1.5 : 2.7;
    T([0, -w], [0, w], [ahead ? 3.2 : bend, w], [ahead ? 3.2 : bend, -w]);
    if (ahead) T([3.1, -0.36], [3.2, 0], [3.1, 0.36], [5, 0]);
    for (const [on, k] of [[inner, -1], [outer, 1]]) if (on) {
      // Schaft läuft im Bogen zur Seite; quer zur Fahrtrichtung ist er breiter, weil die Zeichen in der Länge gestreckt sind
      const edge = (from, x0, to) => Array.from({ length: 6 }, (_, i) => { const t = i / 5, u = 1 - t; return [u * u * from + 2 * u * t * to + t * t * to, (u * u * x0 + 2 * u * t * x0 + t * t * 0.4) * k]; });
      const out = edge(bend, -w, bend + 1.45), inn = edge(bend, w, bend + 0.95);
      for (let i = 0; i < 5; i++) T(out[i], out[i + 1], inn[i + 1], inn[i]);
      T([bend + 0.45, 0.4 * k], [bend + 2.2, 0.36 * k], [bend + 1.45, 0.88 * k]);
    }
  }
}

/** Bisheriges Verfahren aus `crossing.rs` zum Vergleich: gespiegelte Projektion mit harter Naht, Auswahl im Shader. */
function buildOld(cfg) {
  const lay = layout({ ...cfg, arms: cfg.arms.map(a => ({ ...a, left: false, right: false, flare: 0 })) }), { main, branch, rims, inside } = lay, M = main.path, dist = rimField(rims), out = [];
  const limit = branch.length ? Math.max(6, ...lay.corners.map(c => Math.max(c.t.main ? Math.abs(c.st - lay.centre) : 0, c.s))) + 3 : 0;
  const straight = (r, a, b) => {
    const mesh = new Mesh(r.main && a >= lay.centre && r.second != null ? r.second : r.surface, "Straße"), st = [];
    for (let s = a; s < b; s += 1.5) st.push(s); st.push(b);
    const surf = SURFACES[mesh.surface], bands = st.map(s => crossBands(surf, r.half(s), 10, true));
    for (let b = 0; b < bands[0].length; b++) mesh.rows(st.map((s, i) => bands[i][b].map(([x, v]) => { const q = r.path.side(s, r.half(s) - x); return [q, uvOf(surf, s, v), clamp(dist(q) / FADE, 0, 1)]; })));
    out.push(mesh);
  };
  if (main.ring) straight(main, 0, M.len); else { straight(main, 0, lay.centre - limit + 2.5); straight(main, lay.centre + limit - 2.5, M.len); }
  for (const r of branch) straight(r, main.ring ? main.half(0) : limit - 2.5, r.path.len);
  // Fläche im Raster: x, y, längs/quer Hauptstraße, längs/quer Einmündung, Naht, Deckkraft
  const v = [], step = 0.4, n = Math.ceil((limit + 6) * 2 / step);
  if (main.ring || !branch.length) return { meshes: out, fill: null, surface: main.surface };
  const o = M.at(lay.centre).p, node = (i, j) => {
    const q = [o[0] - n * step / 2 + i * step, o[1] - n * step / 2 + j * step], m = M.project(q), h = main.half(m.s), near = branch.map(r => { const p = r.path.project(q), e = Math.max(0, -p.s); return { p, d: Math.hypot(p.lat, e), r }; }).sort((a, b) => a.d - b.d);
    let fade = 1;
    for (const [r, s, sg] of [[main, lay.centre - limit, -1], [main, lay.centre + limit, 1], ...branch.map(r => [r, limit, 1])]) { const p = r.path.project(q); if (Math.abs(p.lat) < r.half(p.s) + 1 && (r.main || p.s > 0)) fade = Math.min(fade, clamp((s - p.s) * sg / 2.5, 0, 1)); }
    const w = dist(q), ok = inside(q);
    return { q, m, h, near, a: fade * clamp((ok ? w : -w) / FADE, -4, 1), ok };
  };
  const grid = []; for (let i = 0; i <= n; i++) { grid.push([]); for (let j = 0; j <= n; j++) grid[i].push(node(i, j)); }
  for (let i = 0; i < n; i++) for (let j = 0; j < n; j++) {
    const c = [grid[i][j], grid[i + 1][j], grid[i + 1][j + 1], grid[i][j + 1]];
    if (!c.some(x => x.a > 0)) continue;
    const r = c[0].near[0].r;
    const put = x => { const b = x.near.find(y => y.r === r), bh = r.half(b.p.s); v.push(x.q[0], x.q[1], x.m.s, 0.5 - 0.5 * x.m.lat / x.h, b.p.s, 0.5 - 0.5 * b.p.lat / bh, Math.abs(x.m.lat) - Math.max(x.h, b.d), x.a); };
    for (const k of [0, 1, 2, 0, 2, 3]) put(c[k]);
  }
  return { meshes: out, fill: new Float32Array(v), surface: main.surface };
}
