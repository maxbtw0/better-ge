// node research/road_junctions/check.js [Anzahl] [Teil/Teile] – baut viele Kreuzungen und prüft: keine NaN, keine Lücke im Belag, UV-Dehnung im Rahmen.
const fs = require("fs"), path = require("path");
global.SURFACES = new Function(fs.readFileSync(path.join(__dirname, "index.html"), "utf8").match(/const SURFACES = [\s\S]*?\];/)[0] + "return SURFACES;")();
global.REPAIR = { fresh: [0, 6], old: [5, 0, 1] };
const core = new Function("SURFACES", fs.readFileSync(path.join(__dirname, "core.js"), "utf8") + "return {build,layout};")(SURFACES);
const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
const { PRESETS, BASE, newArm, DIRT, LIGHT } = new Function(app.slice(app.indexOf("const newArm"), app.indexOf("let cfg")) + "return {PRESETS,BASE,newArm,DIRT,LIGHT};")();
let seed = 1; const rnd = (a, b) => { seed = (seed * 16807) % 2147483647; return a + seed / 2147483647 * (b - a); };
const cases = Object.entries(PRESETS);
for (let k = 0; k < +(process.argv[2] || 60); k++) {
  const n = 3 + Math.floor(rnd(0, 3)), start = rnd(0, 360), arms = [];
  for (let i = 0; i < n; i++) arms.push(newArm(Math.round(start + (i + rnd(-.22, .22)) * 360 / n + 360) % 360, { ...[{}, LIGHT, DIRT][Math.floor(rnd(0, 3))], bend: rnd(-40, 40), flare: rnd(0, 1) < .3 ? 3 : 0, left: rnd(0, 1) < .25, right: rnd(0, 1) < .25, cut: rnd(0, 1) < .5 ? -1.6 : rnd(-3, 20), soft: rnd(0, 1) < .5 ? 0 : rnd(0, 6), seam: rnd(0, 1) < .3 }));
  cases.push([`Zufall ${k}`, { arms, main: [0, Math.floor(n / 2)], core: rnd(0, 1) < .3 ? 0 : -1, repairs: rnd(0, 1), radius: rnd(3, 25), mainRadius: rnd(12, 50), kind: rnd(0, 1) < .15 ? "ring" : "cross" }]);
}
const [part, parts] = (process.argv[3] || "0/1").split("/").map(Number);
let bad = 0, done = 0;
for (const [index, [name, p]] of cases.entries()) {
  if (index % parts !== part) continue;
  done++;
  if (process.env.ONLY && process.env.ONLY !== name) continue;
  const cfg = { ...BASE, ...p }, t = Date.now(); let b;
  try { b = core.build(cfg, process.env.DETAIL ? +process.env.DETAIL : cfg.detail); } catch (e) { console.log("FEHLER", name, e.message); bad++; continue; }
  const ms = Date.now() - t, nan = b.meshes.some(m => m.v.some(x => !Number.isFinite(x)));
  // Deckkraft auf ein 0,25-m-Raster legen: innerhalb der Ränder muss irgendeine Lage voll decken
  const S = 0.25, N = 320, best = new Float32Array(N * N), stretch = [];
  for (const m of b.meshes) for (let k = 0; k < m.i.length; k += 3) {
    const [A, B, C] = [0, 1, 2].map(o => m.v.slice(m.i[k + o] * 5, m.i[k + o] * 5 + 5)), det = (B[0] - A[0]) * (C[1] - A[1]) - (C[0] - A[0]) * (B[1] - A[1]);
    if (Math.abs(det) < 1e-6) continue;
    const du = ((B[2] - A[2]) * (C[1] - A[1]) - (C[2] - A[2]) * (B[1] - A[1])) / det, dv = ((C[2] - A[2]) * (B[0] - A[0]) - (B[2] - A[2]) * (C[0] - A[0])) / det;
    if (m.name === "Rundung" && A[4] + B[4] + C[4] > 1.5) stretch.push(Math.hypot(du, dv) * SURFACES[m.surface].repeat);
    const xs = [A[0], B[0], C[0]], ys = [A[1], B[1], C[1]], g = v => v / S + N / 2;
    for (let i = Math.max(0, Math.ceil(g(Math.min(...xs)))); i <= Math.min(N - 1, g(Math.max(...xs))); i++) for (let j = Math.max(0, Math.ceil(g(Math.min(...ys)))); j <= Math.min(N - 1, g(Math.max(...ys))); j++) {
      const x = (i - N / 2) * S, y = (j - N / 2) * S, u = ((x - A[0]) * (C[1] - A[1]) - (C[0] - A[0]) * (y - A[1])) / det, v = ((B[0] - A[0]) * (y - A[1]) - (x - A[0]) * (B[1] - A[1])) / det;
      if (u < -1e-6 || v < -1e-6 || u + v > 1.000001) continue;
      const a = A[4] + (B[4] - A[4]) * u + (C[4] - A[4]) * v; best[i * N + j] = Math.max(best[i * N + j], a);
    }
  }
  // Löcher: schwach gedeckte Punkte, die nicht in der Nähe eines Fahrbahnrands liegen, aber von Belag umgeben sind
  const near = new Uint8Array(N * N);
  for (const r of b.rims) for (const q of r) for (let i = -3; i <= 3; i++) for (let j = -3; j <= 3; j++) {
    const x = Math.round(q[0] / S + N / 2) + i, y = Math.round(q[1] / S + N / 2) + j;
    if (x >= 0 && y >= 0 && x < N && y < N) near[x * N + y] = 1;
  }
  let holes = 0, where = "";
  for (let i = 4; i < N - 4; i++) for (let j = 4; j < N - 4; j++) {
    if (best[i * N + j] > 0.75) continue;
    const x = (i - N / 2) * S, y = (j - N / 2) * S;
    if (near[i * N + j]) continue;
    if ([[1, 0], [-1, 0], [0, 1], [0, -1]].filter(([u, v]) => [1, 2, 3, 4].some(k => best[(i + u * k) * N + j + v * k] > 0.75)).length >= 2) { holes++; where ||= `${x},${y}`; }
  }
  stretch.sort((a, b) => a - b);
  const st = q => (stretch[Math.floor(q * (stretch.length - 1))] || 0).toFixed(2), island = cfg.kind === "ring" && best[N / 2 * N + N / 2] > 0, wrong = nan || island || holes > 3;
  if (wrong) bad++;
  if (wrong || !name.startsWith("Zufall")) console.log(b.meshes.reduce((n, m) => n + m.i.length / 3, 0), "Dreiecke", wrong ? "SCHLECHT" : "ok", name, `${ms} ms`, `Löcher ${holes} ${where}`, `Längsmaßstab 5/95 %: ${st(.05)}/${st(.95)}`, nan ? "NaN" : "", island ? "Mittelinsel zugebaut" : "", wrong && name.startsWith("Zufall") ? process.env.FULL ? JSON.stringify(p) : "" : "");
}
console.log(`${done} Kreuzungen, ${bad} schlecht`);
process.exitCode = bad ? 1 : 0;
