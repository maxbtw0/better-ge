// Kreuzungsbelag aus überlappenden Lagen. Jede Lage ist ein Netz mit UV und Deckkraft je Ecke, mehr braucht das Spiel nicht:
//   1. Hauptstraße läuft als Band ungebrochen durch.
//   2. Jede Einmündung läuft als Band bis in die Hauptstraße und blendet dort aus.
//   3. Rundungen: Asphalt läuft in Richtung der Einmündung weiter, nur ein schmaler Streifen folgt dem Rand. Bei Feldwegen
//      folgt der ganze Belag dem Rand wie Fahrspuren.
//   4. Flicken: dasselbe Band versetzt, fleckig darüber, gegen sichtbare Wiederholung.
// Keine Spiegelung, keine Naht: Lagen, die aneinander anschließen, haben dort dieselben UV.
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

/** Erster Schnitt zweier Linienzüge [{q, s}], gemessen an `a`. */
function crossing(a, b) {
  for (let i = 0; i + 1 < a.length; i++) {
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
  const extra = (a, d) => a.flare * (1 - smooth((d - 14) / 14));
  const roads = [];
  let main, sides, centre = 0;
  if (ring) {
    const r = Math.max(cfg.ringRadius - cfg.ringWidth / 2, 3), n = Math.ceil(2 * Math.PI * r / 0.8);
    const pts = Array.from({ length: n }, (_, i) => [r * Math.cos(i / n * 2 * Math.PI), r * Math.sin(i / n * 2 * Math.PI)]);
    main = { path: new Path(pts, true), half: () => cfg.ringWidth / 2, surface: cfg.ringSurface, main: true, ring: true, lines: cfg.ringLines };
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
    const half = s => { const d = Math.abs(s - centre), t = smooth((s - centre + 6) / 12); return lerp(A.width / 2 + extra(A, d) / 2, B.width / 2 + extra(B, d) / 2, t); };
    main = { path, half, surface: A.surface, main: true, lines: A.lines, arms: [ia, ib], ends: [A, B] };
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
    roads.push({ path, half: s => a.width / 2 + extra(a, s) / 2, surface: a.surface, lines: a.lines, arm: i, side, s0, a, apron: a.apron });
  }
  // Stärkere Straße zuerst: breiter gewinnt, Feldwege zuletzt
  const rank = r => (SURFACES[r.surface].dirt ? 0 : 100) + r.half(0);
  const branch = roads.slice(1).sort((x, y) => rank(y) - rank(x));
  roads.splice(1, roads.length - 1, ...branch);
  roads.forEach((r, i) => { r.id = i; });

  const edgeLine = (r, side, off, a, b, step = 0.7) => {
    const n = Math.max(2, Math.ceil((b - a) / step)), out = [];
    for (let i = 0; i <= n; i++) { const s = lerp(a, b, i / n); out.push({ s, q: r.path.side(s, side * (r.half(s) + off)) }); }
    return out;
  };
  const rims = [], corners = [];
  const edges = [];
  const line = (r, side, a, b) => { if (b - a > 0.05) { edges.push({ r, side, a, b }); rims.push(edgeLine(r, side, 0, a, b, 0.5).map(x => x.q)); } };
  /** Rundung zwischen Straße r (Rand `side`) und t (Rand `other`). Zu große Radien werden verkleinert. */
  const corner = (r, side, t, other, want) => {
    for (let R = want; R > 0.2; R *= 0.85) {
      const hit = crossing(edgeLine(r, side, R, -2 * r.half(0) - 2, r.path.len), edgeLine(t, other, R, 0, t.path.len));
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
    const a = c.r.path.side(c.s, c.side * c.r.half(c.s)), da = c.r.path.at(c.s).d.map(v => -v);
    const b = c.t.path.side(c.st, c.other * c.t.half(c.st)), dt = c.t.path.at(c.st).d;
    // Weiter in die Richtung, die vom Schnitt der beiden Achsen weg zeigt
    c.out = c.t.main ? (c.side === c.r.plus ? 1 : -1) : 1;
    c.da = da; c.db = dt.map(v => v * c.out);
    c.pts = arc(a, da, b, c.db, 0.45);
    rims.push(c.pts);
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
  return { roads, main, branch, corners, rims, edges, centre, gaps };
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

class Mesh {
  constructor(surface, name) { this.surface = surface; this.name = name; this.v = []; this.i = []; this.count = 0; }
  vertex(q, uv, alpha) { this.v.push(q[0], q[1], uv[0], uv[1], alpha); return this.count++; }
  /** Zeilen gleich langer Ecken; ganz durchsichtige Vierecke entfallen. */
  rows(rows) {
    const ids = new Map(), get = (i, j) => { const k = i * 1000 + j; if (!ids.has(k)) ids.set(k, this.vertex(...rows[i][j])); return ids.get(k); };
    for (let i = 0; i + 1 < rows.length; i++) for (let j = 0; j + 1 < rows[i].length; j++) {
      if (rows[i][j][2] + rows[i][j + 1][2] + rows[i + 1][j][2] + rows[i + 1][j + 1][2] < 0.004) continue;
      const a = get(i, j), b = get(i, j + 1), c = get(i + 1, j + 1), d = get(i + 1, j);
      this.i.push(a, b, c, a, c, d);
    }
  }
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

function build(cfg) {
  const lay = layout(cfg), dist = rimField(lay.rims), { main, branch, corners } = lay, M = main.path, meshes = [];
  const wob = (q, seed) => (noise(q, 2.4, seed) + 0.5 * noise(q, 0.9, seed + 7) - 0.75) * 2 * cfg.wobble;
  const edge = q => clamp(dist(q) / FADE, 0, 1);
  const reach = lay.corners.reduce((m, c) => Math.max(m, c.s), 8) + 6;
  const stations = (r, a, b) => {
    const mid = r.main ? lay.centre : 0, out = [a];
    while (out[out.length - 1] < b - 0.01) { const s = out[out.length - 1]; out.push(Math.min(b, s + (r.ring || Math.abs(s - mid) < reach + 10 ? 0.6 : 2))); }
    return out;
  };
  // Tiefe innerhalb der Hauptstraße, vom Rand der Einmündung aus gezählt
  const depthMain = (q, side) => { const { s, lat } = M.project(q); return main.half(s) - side * lat; };
  const mouth = (r, q, shift = 0) => {
    const d = depthMain(q, r.side) + wob(q, 11), full = 2 * main.half(M.project(q).s), a = Math.min(cfg.mouthStart, full * 0.25), b = Math.min(cfg.blend, full * 0.8 - a);
    return 1 - smooth((d + shift - a) / Math.max(b, 0.05));
  };
  // Schwächere Einmündung blendet in jeder stärkeren aus
  const under = (r, q, skip) => {
    let k = 1;
    for (const t of branch) {
      if (t.id >= r.id || t === skip) continue;
      const { s, lat } = t.path.project(q);
      if (s < 0 || s > t.path.len) continue;
      const h = t.half(s), d = h - Math.abs(lat) + wob(q, 23);
      k *= 1 - smooth((d - h * 0.25) / Math.max(0.1, Math.min(cfg.blend, h * 0.7)));
    }
    return k;
  };
  const wrap = main.ring ? r => { const s = SURFACES[r.surface]; return Math.max(1, Math.round(M.len / s.repeat)) * s.repeat / M.len; } : () => 1;
  /** Band entlang einer Straße. */
  const ribbon = (r, surface, a, b, alpha, name, shift = 0, flip = false) => {
    const surf = SURFACES[surface], mesh = new Mesh(surface, name), st = stations(r, a, b), k = r.ring ? wrap(r) : 1;
    const n = Math.max(4, Math.ceil(2 * Math.max(...st.map(s => r.half(s))) / 0.6)), bands = st.map(s => crossBands(surf, r.half(s), n));
    for (let b = 0; b < bands[0].length; b++) mesh.rows(st.map((s, i) => bands[i][b].map(([x, v, m]) => {
      const q = r.path.side(s, r.half(s) - x), across = flip ? surf.road[0] + surf.road[1] - v : v;
      return [q, uvOf(surf, s * k + shift, across), m * alpha(q, s, x)];
    })));
    meshes.push(mesh);
  };
  /** Dasselbe Band versetzt und fleckig: bricht die Wiederholung. */
  const patches = (r, surface, a, b, alpha, seed) => {
    if (cfg.patches <= 0) return;
    const surf = SURFACES[surface], margin = (surf.edge ? surf.edgeWidth : 0.3) + 0.3, limit = 0.75 - 0.5 * cfg.patches;
    ribbon(r, surface, a, b, (q, s, x) => {
      const h = r.half(s), rim = smooth((Math.min(x, 2 * h - x) - margin) / 0.8);
      return alpha(q, s, x) * rim * smooth((blotch(q, cfg.patchSize, seed) - limit + 0.15) / 0.3);
    }, "Flicken", surf.repeat * (0.37 + 0.11 * seed % 0.3), !surf.centred);
  };
  /** Belag folgt dem Rand der Rundung: Streifen parallel zum Rand, am Ansatz mit denselben UV wie das Band. */
  const sweep = (c, surface, alpha) => {
    const { r, t } = c, surf = SURFACES[surface], half = r.half(c.s), full = 2 * half, mesh = new Mesh(surface, "Rundung");
    const lead = 3.5, pts = c.pts.slice(), startDir = r.path.at(c.s).d;
    // Über den Ansatz an der anderen Straße hinaus, dort läuft die Lage aus
    for (let x = 0.5; x <= lead + 0.01; x += 0.5) { const s = c.st + c.out * x; pts.push(t.path.side(s, c.other * t.half(s))); }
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
    const own = q => { const { s, lat } = r.path.project(q), h = r.half(s), d = h - c.side * lat + wob(q, 31) * 0.5; return 1 - smooth((d - h * 0.3) / (h * 1.1)); };
    // Jenseits der anderen Straße hat die Rundung nichts verloren: Tiefe nur von ihrem eigenen Rand aus zählen
    const beyond = q => {
      if (t.main) return 1;
      const { s, lat } = t.path.project(q), h = t.half(s), d = h - c.other * lat + wob(q, 23);
      return 1 - smooth((d - h * 0.25) / Math.max(0.1, Math.min(cfg.blend, h * 0.7)));
    };
    // Streifen k nutzt nur die Fahrbahn der Textur ohne deren Ränder, sonst liefe ein Randstreifen quer durch die Fläche
    const w = surf.edge ? clamp(surf.edgeWidth, FADE, full * 0.3) : 0, lo = Math.max(w, full * 0.04), hi = full - lo, step = (hi - lo) * 0.75, lap = (hi - lo) * 0.25;
    const paved = !surf.dirt, count = paved ? 1 : Math.max(1, Math.ceil((deep - hi) / step) + 1), [v0, v1] = window_(surf, full - 2 * w);
    const across = d => { // vom Rand nach innen, auf derselben Seite wie beim Band
      const at = c.side > 0 ? d : full - d;
      return clamp(lerp(v0, v1, (at - w) / (full - 2 * w)), ...surf.road);
    };
    // Zum Ende hin schmaler werden statt stumpf aufzuhören
    const taper = cfg.blend + cfg.mouthStart;
    // Ausklang entlang des Rands der anderen Straße, gilt für jeden Streifen
    const cover = (q, i) => {
      const a = edge(q) * beyond(q) * alpha(q, taper * smooth((along[i] - tail + 3) / (whole - tail + 3)));
      return along[i] > tail + 1 ? a * (1 - smooth((along[i] - tail - 1) / (whole - tail - 1))) : a;
    };
    // Asphalt: neben dem Band der Einmündung weitere gerade Bahnen in ihrer Richtung, jede im Maßstab der Textur.
    // `spots`: dieselben Bahnen fleckig in Richtung der anderen Straße, damit große Flächen nicht gestreift wirken
    const m = Math.max(3, Math.ceil(deep / 0.6)), points = pts.map((p, i) => Array.from({ length: m + 1 }, (_, j) => { const q = add(p, nrm[i], deep * j / m); return { q, a: cover(q, i) }; }));
    const lanes = spots => {
      const [r0, r1] = surf.road, W = (r1 - r0) * surf.repeat * 0.92, soft = Math.min(1.6, W * 0.22), pitch = W - 2 * soft, limit = 0.75 - 0.5 * cfg.patches;
      const [ref, sign] = spots ? [t, c.other] : [r, c.side], grid = points.map((row, i) => row.map(g => {
        const at = ref.path.project(g.q), ramp = spots ? 1 : smooth(along[i] / 6), out = sign * at.lat - (spots ? t.half(at.s) - 3 : half - w * ramp);
        const spot = spots ? smooth((blotch(g.q, cfg.patchSize, 71) - limit + 0.2) / 0.4) * smooth((sign * at.lat - t.half(at.s) + 1) / 2) * smooth((c.side * r.path.project(g.q).lat - half + 1.5) / 2) : 1;
        return { q: g.q, s: at.s, out, ramp, a: g.a * spot };
      }));
      const far = Math.max(...grid.flat().map(g => g.a > 0 ? g.out : -9));
      for (let k = 0; k * pitch < far + soft; k++) mesh.rows(grid.map(row => row.map(g => {
        const x = g.out - k * pitch, lead = k ? soft : Math.max(0.05, soft * g.ramp);
        const a = g.a * smooth((x + lead) / lead) * (1 - smooth((x - pitch) / soft));
        return [g.q, uvOf(surf, g.s + (k + 1) * surf.repeat * 0.43 + (sign > 0 ? 0 : surf.repeat * 0.2), r0 + (r1 - r0) * clamp(0.04 + 0.92 * (x + soft) / W, 0, 1)), a];
      })));
    };
    const band = Math.min(deep, Math.max(cfg.rimDepth, w));
    const strip = (cols, k, fadeIn) => mesh.rows(pts.map((p, i) => cols.map(([d, v, m = 1]) => {
      const q = add(p, nrm[i], d), u = c.s - along[i] + k * surf.repeat * 0.43;
      let a = m * cover(q, i) * own(q);
      if (paved) a *= 1 - smooth((d + wob(q, 61) * 0.6 - band * 0.25) / (band * 0.75));
      if (fadeIn != null) a *= smooth((d - fadeIn) / lap);
      return [q, uvOf(surf, u, v), a];
    })));
    const columns = (a, b, k) => { const m = Math.max(2, Math.ceil((b - a) / 0.6)); return Array.from({ length: m + 1 }, (_, j) => { const d = lerp(a, b, j / m); return [d, across(d - k * step)]; }); };
    if (paved) { lanes(false); if (cfg.patches > 0) lanes(true); }
    strip([[0, across(0)], ...columns(FADE, paved ? band : Math.min(deep, hi), 0)], 0);
    if (surf.edge) { const [e0, e1] = surf.edge; strip([[0, e0], [FADE, lerp(e0, e1, FADE / w)], [w * 0.55, lerp(e0, e1, 0.55)], [w, e1, 0]], 0); }
    for (let k = 1; k < count; k++) strip(columns(k * step + lo, Math.min(deep, k * step + hi), k), k, k * step + lo);
    meshes.push(mesh);
  };

  // 1. Hauptstraße
  const solid = q => edge(q);
  ribbon(main, main.surface, 0, M.len, solid, "Hauptstraße");
  if (!main.ring || cfg.patches) patches(main, main.surface, 0, M.len, solid, 1);
  if (main.second != null) {
    const on = (q, s) => edge(q) * smooth((s - lay.centre + wob(q, 41) - 0) / Math.max(cfg.blend, 0.1));
    ribbon(main, main.second, Math.max(0, lay.centre - 3), M.len, on, "Hauptstraße 2");
    patches(main, main.second, Math.max(0, lay.centre - 3), M.len, on, 2);
  }
  // 2. Einmündungen, stärkste zuerst
  for (const r of branch) {
    const lays = [];
    const past = (q, x) => { const d = -depthMain(q, r.side) + wob(q, 53) * 1.4; return smooth((d - x + cfg.blend / 2) / Math.max(cfg.blend, 0.1)); };
    if (r.apron > 0 && r.surface !== main.surface) lays.push([main.surface, (q, skip, shift) => mouth(r, q, shift) * under(r, q, skip)], [r.surface, (q, skip) => past(q, r.apron) * under(r, q, skip)]);
    else lays.push([r.surface, (q, skip, shift) => mouth(r, q, shift) * under(r, q, skip)]);
    lays.forEach(([surface, f], k) => {
      const all = q => edge(q) * f(q);
      ribbon(r, surface, 0, r.path.len, all, k || lays.length === 1 ? "Einmündung" : "Anschluss");
      patches(r, surface, 0, r.path.len, all, 3 + r.id * 2 + k);
      for (const c of corners) if (c.r === r) sweep(c, surface, (q, shift) => f(q, c.t, shift));
    });
  }
  return { ...lay, meshes, marks: markings(cfg, lay) };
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
  for (const e of lay.edges) if (hasEdge(e.r)) for (const [a, b] of visible(e.r, e.side, e.a, e.b)) along(e.r, a, b, s => e.side * (e.r.half(s) - inset), W);
  // Unterbrochener Breitstrich über Einmündungen, innen bündig mit der Randlinie. Beginnt erst, wo die Rundung ihn freigibt
  if (hasEdge(main) && cfg.guide) for (const side of [1, -1]) for (let [a, b] of lay.gaps[side]) {
    if (b < a) b += M.len;
    const room = s => { const c = corners.find(c => c.t.main && c.other === side && Math.abs(((c.st - s) % M.len + M.len * 1.5) % M.len - M.len / 2) < 0.1); return c && hasEdge(c.r) ? Math.sqrt(1.4 * c.R) : 0.75; };
    const x0 = a + room(a), x1 = b - room(b), n = Math.max(1, Math.round((x1 - x0 + 1.5) / 3)), l = (x1 - x0) / (2 * n - 1);
    for (let k = 0; k < n; k++) for (const [x, y] of visible(main, side, x0 + 2 * k * l, x0 + (2 * k + 1) * l)) if (y - x > l * 0.6) along(main, x, y, s => side * (main.half(s) - inset - W / 2 + broad / 2), broad);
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
      if (from != null) along(main, 0, from, 0, W, dash);
      along(main, from != null ? zs[0][0] + 0.5 : 0, to != null ? zs[1][0] - 0.5 : M.len, 0, W, dash);
      if (to != null) along(main, to, M.len, 0, W, dash);
    }
  }
  for (const r of branch) {
    const a = arm(r), h = r.half(0), own = a.oneLane ? [-1, 1] : cfg.leftHand ? [-1, 0] : [0, 1];
    // Abstand von der Hauptstraße und von stärkeren Einmündungen, geprüft an den genannten Stellen quer
    const free = (at, gap) => {
      const ok = x => at.every(k => {
        const q = r.path.side(x, k * h), m = M.project(q);
        return r.side * m.lat > main.half(m.s) + gap && branch.every(t => { if (t.id >= r.id) return true; const p = t.path.project(q); return p.s < 0 || Math.abs(p.lat) > t.half(p.s) + gap * 0.3; });
      });
      let s = 0; while (s < r.path.len - 5 && !ok(s)) s += 0.25; return s;
    };
    const corner = Math.max(free([-1, 0, 1], 0.3), ...corners.filter(c => c.r === r || c.t === r).map(c => c.r === r ? c.s : c.st));
    // Eine Wartelinie braucht es nur, wenn der Rand der Hauptstraße nicht schon unterbrochen markiert ist (RMS-1 4.7.1)
    const control = a.control === "auto" ? (hasEdge(main) && cfg.guide || dirty(r) ? "keine" : "warte") : a.control;
    let stop = free(own.map(k => k * 0.9).concat(0), 1), axis = free([0], 1.2);
    if (a.zebra) { zebra(r, corner + 0.5, 1); stop = axis = corner + 4.5; }
    const wide = r.half(stop) - (hasEdge(r) ? inset + W : 0.15), lo = own[0] ? -wide : W, hi = own[1] ? wide : -W;
    if (control === "halt") along(r, stop, stop + 0.5, (lo + hi) / 2, hi - lo);
    if (control === "warte") { const n = Math.max(1, Math.floor((hi - lo + 0.25) / 0.75)), x0 = (lo + hi) / 2 - (n * 0.75 - 0.25) / 2; for (let k = 0; k < n; k++) along(r, stop, stop + 0.5, x0 + 0.25 + k * 0.75, 0.5); }
    if (r.lines === "keine" || a.oneLane) continue;
    // Vor dem Knoten Warnlinie, davor Leitlinie. Vom Knoten aus gezählt, damit der erste Strich dort sitzt
    const from = control === "keine" ? axis : Math.min(stop, axis), n = 3, end = from + n * (warn[0] + warn[1]);
    along(r, from, end, 0, W, warn);
    along(r, end + cfg.gap - warn[1], r.path.len, 0, W, dash);
  }
  return tri;
}

/** Bisheriges Verfahren aus `crossing.rs` zum Vergleich: gespiegelte Projektion mit harter Naht, Auswahl im Shader. */
function buildOld(cfg) {
  const lay = layout(cfg), { main, branch, rims } = lay, M = main.path, dist = rimField(rims), out = [];
  const roads = [main, ...branch];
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
  // Fläche einer Rundung: vom Bogen über die Achsen beider Straßen zurück, den Rest decken die Bänder
  for (const c of lay.corners) {
    const axis = (r, a, b) => Array.from({ length: 25 }, (_, k) => r.path.at(lerp(a, b, k / 24)).p);
    c.poly = [...c.pts, ...axis(c.t, c.st, c.t.main ? c.r.s0 : 0), ...axis(c.r, 0, c.s)];
  }
  const inside = q => roads.some(r => { const p = r.path.project(q); return p.s >= 0 && p.s <= r.path.len && Math.abs(p.lat) <= r.half(p.s) + 0.05; }) || lay.corners.some(c => {
    const poly = c.poly;
    let on = false;
    for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) if (poly[i][1] > q[1] !== poly[j][1] > q[1] && q[0] < (poly[j][0] - poly[i][0]) * (q[1] - poly[i][1]) / (poly[j][1] - poly[i][1]) + poly[i][0]) on = !on;
    return on;
  });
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
