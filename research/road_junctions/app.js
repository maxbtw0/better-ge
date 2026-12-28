// Oberfläche und Zeichnen der Kreuzungsdemo. Das Verfahren selbst steht in core.js.
"use strict";
const $ = s => document.querySelector(s);
const newArm = (angle, o = {}) => ({ angle, width: 7.5, surface: 0, bend: 0, offset: 0, radius: 0, flare: 0, cut: -1.6, soft: 2.2, seam: false, left: false, right: false, laneLength: 20, lines: "rand", control: "auto", zebra: false, oneLane: false, ...o });
const BASE = { kind: "cross", main: [0, 1], mainRadius: 25, radius: 8, length: 70, ringRadius: 16, ringWidth: 7, ringSurface: 0, ringLines: "rand",
  core: -1, laneWidth: 3.25, taper: 20, arrows: true, repairs: 0, repairSize: 1, repairSeam: 0.25, repairWear: 0.7, repairSeed: 1, repairOver: true, cracks: 0,
  blend: 2.2, mouthStart: 0.5, wobble: 0.5, cell: 11, flow: "auto", rimDepth: 2.8, detail: 1, lines: true, guide: true, lineWidth: 0.12, dash: 4, gap: 8, leftHand: false };
const DIRT = { width: 3.5, surface: 2, lines: "keine", control: "keine", oneLane: true }, LIGHT = { width: 6, surface: 1, lines: "mitte" };
const PRESETS = {
  "T-Kreuzung": { arms: [newArm(180), newArm(0), newArm(270)] },
  "Kreuzung": { arms: [newArm(180), newArm(0), newArm(270), newArm(90)] },
  "Hell in dunkel": { arms: [newArm(180), newArm(0), newArm(270, LIGHT)] },
  "Feldweg": { radius: 6, arms: [newArm(180), newArm(0), newArm(270, DIRT)] },
  "Feldweg befestigt": { radius: 7, arms: [newArm(180, LIGHT), newArm(0, LIGHT), newArm(265, { ...DIRT, cut: 7 })] },
  "Nur Feldwege": { radius: 5, arms: [newArm(180, DIRT), newArm(0, DIRT), newArm(285, DIRT)] },
  "Schräg": { radius: 10, arms: [newArm(180), newArm(0), newArm(310), newArm(130, LIGHT)] },
  "Y": { mainRadius: 30, radius: 12, arms: [newArm(270), newArm(35), newArm(145)] },
  "Abknickend": { mainRadius: 18, arms: [newArm(180), newArm(270), newArm(0, LIGHT), newArm(90, DIRT)] },
  "Versetzt": { arms: [newArm(180), newArm(0), newArm(270, { offset: -9 }), newArm(90, { offset: 9, ...LIGHT })] },
  "Fünf Arme": { radius: 9, arms: [newArm(180), newArm(0), newArm(250), newArm(305, LIGHT), newArm(85, DIRT)] },
  "Neu gebaut": { core: 0, repairs: 0.5, cracks: 0.3, arms: [newArm(180, { surface: 1, cut: 4, soft: 0, seam: true }), newArm(0, { surface: 1, cut: 4, soft: 0, seam: true }), newArm(270, { ...LIGHT, cut: 6, soft: 0, seam: true })] },
  "Abbiegestreifen": { radius: 12, length: 90, arms: [newArm(180, { right: true }), newArm(0, { left: true }), newArm(270, { left: true })] },
  "Große Kreuzung": { radius: 16, length: 90, arms: [180, 0, 270, 90].map(w => newArm(w, { left: true, right: w < 200, control: w === 270 || w === 90 ? "halt" : "auto" })) },
  "Alte Landstraße": { radius: 10, repairs: 0.9, cracks: 0.5, arms: [newArm(180, { surface: 1, bend: 20 }), newArm(0, { surface: 1, bend: -25 }), newArm(285, LIGHT)] },
  "Kreisverkehr": { kind: "ring", radius: 12, arms: [newArm(180), newArm(0), newArm(270, LIGHT), newArm(80, DIRT)] },
};
let cfg, view = { x: 0, y: 0, zoom: 12 }, mode = "split", show = "bild", split = 0.5, scene = null, old = null;
const load = p => { cfg = structuredClone({ ...BASE, ...p }); };

// ------------------------------------------------------------------ Bedienung
const EL = (tag, o = {}, ...kids) => { const e = Object.assign(document.createElement(tag), o); e.append(...kids); return e; };
const open = new Set(["Vorlagen", "Kreuzung", "Zufahrten"]);
function slider(label, obj, key, min, max, step, unit = "", tip = "") {
  const out = EL("output"), set = () => { out.textContent = (key === "radius" && obj !== cfg && !obj[key]) ? "auto" : `${+(+obj[key]).toFixed(2)}${unit}`; };
  const input = EL("input", { type: "range", min, max, step, value: obj[key], ariaLabel: label, oninput: () => { obj[key] = +input.value; set(); change(); } });
  set(); return EL("label", { className: "f", title: tip }, EL("span", { textContent: label }), input, out);
}
function select(label, obj, key, options, rebuild) {
  const s = EL("select", { onchange: () => { obj[key] = options[s.selectedIndex][0]; change(); if (rebuild) ui(); } });
  options.forEach(([v, t]) => s.append(EL("option", { textContent: t, selected: v === obj[key] })));
  return EL("label", { className: "f" }, EL("span", { textContent: label }), s);
}
const check = (label, obj, key, rebuild) => { const i = EL("input", { type: "checkbox", checked: obj[key], onchange: () => { obj[key] = i.checked; change(); if (rebuild) ui(); } }); return EL("label", { className: "c" }, i, label); };
function group(title, ...kids) { const d = EL("details", { open: open.has(title), ontoggle: () => d.open ? open.add(title) : open.delete(title) }, EL("summary", { textContent: title }), ...kids); return d; }
const button = (t, f, on) => EL("button", { textContent: t, onclick: f, className: on ? "on" : "" });
const surfaces = SURFACES.map((s, i) => [i, s.name]);
const armName = i => `Zufahrt ${i + 1}`;
function ui() {
  const arms = cfg.arms.map((a, i) => [i, armName(i)]), ring = cfg.kind === "ring", isMain = i => !ring && cfg.main.includes(i);
  $("#ui").replaceChildren(
    group("Vorlagen", EL("div", { className: "grid" }, ...Object.keys(PRESETS).map(k => button(k, () => { load(PRESETS[k]); change(); ui(); }))), EL("div", { className: "row" }, button("Zufällige Kreuzung", () => { random(); change(); ui(); }))),
    group("Kreuzung",
      select("Art", cfg, "kind", [["cross", "Kreuzung / Einmündung"], ["ring", "Kreisverkehr"]], true),
      ...(ring ? [slider("Außenradius", cfg, "ringRadius", 9, 35, 0.5, " m"), slider("Ringbreite", cfg, "ringWidth", 4, 12, 0.25, " m"), select("Belag Ring", cfg, "ringSurface", surfaces)]
        : [select("Hauptstraße von", cfg.main, 0, arms, true), select("Hauptstraße nach", cfg.main, 1, arms, true), slider("Kurvenradius Haupt", cfg, "mainRadius", 5, 80, 1, " m", "Nur wirksam, wenn die Hauptstraße abknickt")]),
      slider("Eckradius", cfg, "radius", 1, 40, 0.5, " m"), slider("Länge der Arme", cfg, "length", 40, 150, 5, " m"),
      ...(ring ? [] : [select("Belag Kreuzung", cfg, "core", [[-1, "Wie Hauptstraße"], ...surfaces], true)])),
    group("Zufahrten", ...cfg.arms.map((a, i) => EL("div", { className: "arm" },
      EL("div", { className: "head" }, EL("b", { textContent: armName(i) + (isMain(i) ? " · Hauptstraße" : "") }), cfg.arms.length > (ring ? 1 : 2) ? button("Entfernen", () => { cfg.arms.splice(i, 1); cfg.main = cfg.main.map(m => m > i ? m - 1 : m).map(m => Math.min(m, cfg.arms.length - 1)); if (cfg.main[0] === cfg.main[1]) cfg.main = [0, 1]; change(); ui(); }) : ""),
      select("Belag", a, "surface", surfaces),
      slider("Winkel", a, "angle", 0, 359, 1, "°"), slider("Breite", a, "width", 2.5, 16, 0.25, " m"),
      slider("Biegung", a, "bend", -120, 120, 1, "°"), slider("Aufweitung", a, "flare", 0, 8, 0.25, " m", "Zusätzliche Breite vor der Kreuzung"),
      ...(ring ? [] : [check(cfg.leftHand ? "Rechtsabbieger" : "Linksabbieger", a, "left", true), check(cfg.leftHand ? "Linksabbieger" : "Rechtsabbieger", a, "right", true), ...(a.left || a.right ? [slider("Streifenlänge", a, "laneLength", 5, 80, 1, " m")] : [])]),
      ...(isMain(i) ? [] : [...(ring ? [] : [slider("Versatz", a, "offset", -30, 30, 0.5, " m", "Verschiebt die Einmündung entlang der Hauptstraße")]), slider("Eigener Eckradius", a, "radius", 0, 40, 0.5, " m"),
        select("Regelung", a, "control", [["auto", "Automatisch"], ["keine", "Keine"], ["warte", "Wartelinie"], ["halt", "Haltelinie"]])]),
      ...(isMain(i) && (ring || cfg.core < 0 && (i === cfg.main[0] || cfg.arms[cfg.main[0]].surface === a.surface)) ? [] : [
        slider("Belag beginnt bei", a, "cut", -6, 45, 0.1, " m", "Hier fängt der eigene Belag der Zufahrt an. 0 = Rand der Kreuzung, negativ = erst in der Hauptstraße"),
        slider("Übergang", a, "soft", 0, 10, 0.1, " m", "0 = harter Schnitt wie mit der Säge"), check("Bitumenfuge am Übergang", a, "seam")]),
      select("Linien", a, "lines", [["keine", "Keine"], ["mitte", "Nur Mitte"], ["rand", "Mitte und Rand"]]),
      check("Zebrastreifen", a, "zebra"), ...(isMain(i) ? [] : [check("Einspurig", a, "oneLane")]))),
      cfg.arms.length < 8 ? button("Zufahrt hinzufügen", () => { const t = cfg.arms.map(a => a.angle).sort((a, b) => a - b); let best = 0, at = 0; t.forEach((x, k) => { const g = ((t[(k + 1) % t.length] - x) + 360) % 360 || 360; if (g > best) { best = g; at = (x + g / 2) % 360; } }); cfg.arms.push(newArm(Math.round(at), LIGHT)); change(); ui(); }) : ""),
    ...(ring ? [] : [group("Abbiegestreifen", slider("Breite", cfg, "laneWidth", 2.5, 4, 0.05, " m"), slider("Verziehung", cfg, "taper", 8, 60, 1, " m", "Auf dieser Länge wird die Fahrbahn breiter"), check("Pfeile", cfg, "arrows"))]),
    group("Flicken und Schäden", slider("Straßenflicken", cfg, "repairs", 0, 2, 0.05), slider("Größe", cfg, "repairSize", 0.5, 2, 0.05, "×"), slider("Mit Bitumenfuge", cfg, "repairSeam", 0, 1, 0.05, "", "Anteil der Flicken mit dunkler Fuge"), slider("Abnutzung", cfg, "repairWear", 0, 1, 0.05, "", "Alte Flicken sind im Ton näher an der Straße und am Rand ausgefranst"), slider("Risse", cfg, "cracks", 0, 2, 0.05), check("Flicken überdecken Linien", cfg, "repairOver"), EL("div", { className: "row" }, button("Neu würfeln", () => { cfg.repairSeed = Math.floor(Math.random() * 1e6); change(); }))),
    group("Übergänge und Textur",
      slider("Texturabschnitt", cfg, "cell", 6, 40, 1, " m", "Nach so vielen Metern springt der Belag an eine zufällige andere Stelle der Textur, gegen Wiederholung"),
      select("Belag in Rundungen", cfg, "flow", [["auto", "Automatisch (ab 14 m Radius Kurve)"], ["straight", "Gerade weiter"], ["curve", "Folgt der Kurve"]]),
      slider("Überblendung", cfg, "blend", 0.2, 8, 0.1, " m", "Zwischen Einmündungen und bei gleichem Belag"), slider("Beginn im Rand", cfg, "mouthStart", 0, 3, 0.1, " m", "So weit deckt die Einmündung die Hauptstraße voll ab"),
      slider("Unregelmäßigkeit", cfg, "wobble", 0, 2, 0.05, " m"), slider("Randstreifen", cfg, "rimDepth", 0.5, 8, 0.1, " m", "So breit folgt Asphalt in Rundungen dem Fahrbahnrand"),
      slider("Netz vereinfachen", cfg, "detail", 0, 3, 0.1, "×", "0 = volles Raster. Höher = weniger Dreiecke, gröbere Übergänge")),
    group("Linien", check("Linien anzeigen", cfg, "lines"), EL("div", { className: "row" }, button("Außerorts", () => { cfg.dash = 4; cfg.gap = 8; change(); ui(); }, cfg.dash === 4 && cfg.gap === 8), button("Innerorts", () => { cfg.dash = 3; cfg.gap = 6; change(); ui(); }, cfg.dash === 3 && cfg.gap === 6)), check("Unterbrochene Randlinie über Einmündungen", cfg, "guide"), check("Linksverkehr", cfg, "leftHand"), slider("Linienbreite", cfg, "lineWidth", 0.08, 0.4, 0.01, " m"), slider("Strich", cfg, "dash", 1, 12, 0.5, " m"), slider("Lücke", cfg, "gap", 1, 16, 0.5, " m")),
    group("Einstellungen", EL("div", { className: "row" }, button("Kopieren", async e => { await navigator.clipboard.writeText(JSON.stringify(cfg)); e.target.textContent = "Kopiert"; }), button("Einfügen", () => { const t = prompt("Einstellungen (JSON) einfügen:"); if (!t) return; try { const c = JSON.parse(t); if (!Array.isArray(c.arms) || c.arms.length < 1) throw 0; c.arms = c.arms.map(a => newArm(0, a)); load(c); change(); ui(); } catch { alert("Das sind keine gültigen Einstellungen."); } }))));
  const modes = [["split", "Vergleich"], ["neu", "Neu"], ["alt", "Bisher"]], shows = [["bild", "Bild"], ["lagen", "Lagen"], ["netz", "Netz"], ["uv", "UV"]];
  $("#top").replaceChildren(...modes.map(([k, t]) => button(t, () => { mode = k; ui(); change(); }, mode === k)), EL("span", { style: "width:12px" }), ...shows.map(([k, t]) => button(t, () => { show = k; ui(); draw(); }, show === k)), button("Ansicht zurücksetzen", () => { view = { x: 0, y: 0, zoom: 12 }; draw(); }));
}
function random() {
  const r = (a, b) => a + Math.random() * (b - a), n = 3 + Math.floor(Math.random() * 3), start = r(0, 360), arms = [];
  for (let i = 0; i < n; i++) arms.push(newArm(Math.round(start + (i + r(-0.22, 0.22)) * 360 / n + 360) % 360, { ...[{}, LIGHT, DIRT][Math.floor(r(0, 3))], bend: Math.round(r(-40, 40)) }));
  load({ arms, main: [0, Math.floor(n / 2)], radius: Math.round(r(4, 14)), mainRadius: Math.round(r(15, 50)), kind: Math.random() < 0.15 ? "ring" : "cross" });
}

// ------------------------------------------------------------------ WebGL
const canvas = $("#gl"), over = $("#over"), gl = canvas.getContext("webgl2", { antialias: true, preserveDrawingBuffer: true });
const VS = `#version 300 es
in vec2 p; in vec2 uv; in float a; in vec4 o; uniform vec4 view; out vec2 w, t; out float al; out vec4 ol;
void main(){ w=p; t=uv; al=a; ol=o; gl_Position=vec4((p-view.xy)*view.zw,0,1); }`;
const FS = `#version 300 es
precision highp float; in vec2 w, t; in float al; in vec4 ol; out vec4 c; // kind 0 Lage, 1 bisher, 2 Linie, 3 Gras, 4 Decal
uniform sampler2D tex, noise; uniform int kind, show; uniform vec4 band, tint; uniform float rep;
float fold(float x){ x=mod(x,2.); return x>1.?2.-x:x; }
void main(){
  if(kind==3){ c=vec4(texture(tex,w/6.).rgb*.75,1); return; }
  if(kind==4){ c=texture(tex,t); return; }
  float n=texture(noise,w*.5).r;
  if(kind==2){ c=vec4(vec3(.86,.85,.81)*(.88+.12*n),.93); return; }
  vec2 uv=t; float a=al;
  if(kind==1){ // bisher: gespiegelt, harte Naht bei Versatz 0
    vec2 pl=a>0.?ol.xy:t; float s=fold(pl.y);
    uv=vec2(pl.x/rep,band.x+(band.y-band.x)*(.03+.94*s)); a=ol.w;
    vec2 dx=dFdx(pl.x>1e8?w:w), dy=dFdy(w); float k=(band.y-band.x)/7.5;
    c=textureGrad(tex,uv,vec2(dx.x/rep,dx.x*k),vec2(dy.y/rep,dy.y*k));
  } else c=texture(tex,uv);
  if(show==3){ float q=mod(floor(uv.x*rep)+floor((uv.y-band.x)/(band.y-band.x)*7.),2.); c.rgb=mix(vec3(.15),vec3(fract(uv.x),(uv.y-band.x)/(band.y-band.x),.7),.35+.65*q); }
  if(show==1) c.rgb=mix(c.rgb,tint.rgb,.55);
  // Deckkraft wie vertexPaintShader ALPHA_GRADIENT mit alphaShift 0.1
  a=clamp((-1.+clamp(a,0.,1.)+n+.1)/.1,0.,1.)*step(.001,a);
  c.a=a;
}`;
const compile = (t, s) => { const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x); if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(x)); return x; };
const prog = gl.createProgram(); gl.attachShader(prog, compile(gl.VERTEX_SHADER, VS)); gl.attachShader(prog, compile(gl.FRAGMENT_SHADER, FS));
["p", "uv", "a", "o"].forEach((n, i) => gl.bindAttribLocation(prog, i, n)); gl.linkProgram(prog); gl.useProgram(prog);
const U = Object.fromEntries(["view", "tex", "noise", "kind", "show", "band", "tint", "rep"].map(n => [n, gl.getUniformLocation(prog, n)]));
const tex = {}, aniso = gl.getExtension("EXT_texture_filter_anisotropic");
async function texture(name) {
  const img = new Image(); img.src = TEXTURES[name]; await img.decode();
  const t = tex[name] = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img); gl.generateMipmap(gl.TEXTURE_2D);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR); if (aniso) gl.texParameterf(gl.TEXTURE_2D, aniso.TEXTURE_MAX_ANISOTROPY_EXT, 8);
}
let pool = [];
const buffer = (data, type = gl.ARRAY_BUFFER) => { const b = gl.createBuffer(); pool.push(b); gl.bindBuffer(type, b); gl.bufferData(type, data, gl.STATIC_DRAW); return b; };
function upload(built) {
  const meshes = built.meshes.filter(m => m.i.length).map(m => ({ surface: m.surface, name: m.name, v: buffer(new Float32Array(m.v)), i: buffer(new Uint32Array(m.i), gl.ELEMENT_ARRAY_BUFFER), n: m.i.length, raw: m }));
  const fills = (built.fills || []).map(m => ({ surface: m.surface, name: m.name, v: buffer(new Float32Array(m.v)), i: buffer(new Uint32Array(m.i), gl.ELEMENT_ARRAY_BUFFER), n: m.i.length, raw: m }));
  const decals = Object.entries(built.decals || {}).map(([tex, v]) => ({ tex, v: buffer(new Float32Array(v)), n: v.length / 4 }));
  return { ...built, meshes, fills, decals, fillBuf: built.fill ? buffer(built.fill) : null, markBuf: built.marks?.length ? buffer(new Float32Array(built.marks.flat())) : null };
}
const TINTS = { "Hauptstraße": [.2, .5, 1], "Hauptstraße 2": [.1, .7, .9], "Einmündung": [1, .6, .1], "Anschluss": [1, .85, .3], "Rundung": [.9, .2, .5], "Verbreiterung": [.4, .9, .3], "Ausbesserung": [.8, .8, .2], "Straße": [.5, .5, .5] };
let pending = false;
let settle = 0;
// Während des Ziehens volles Raster zeigen, das Vereinfachen kostet mehr Zeit als alles andere
function change() { clearTimeout(settle); if (pending) return; pending = true; requestAnimationFrame(() => { pending = false; rebuild(true); draw(); settle = setTimeout(() => { rebuild(false); draw(); }, 200); }); }
let error = "";
function rebuild(quick) {
  pool.forEach(b => gl.deleteBuffer(b)); pool = []; error = "";
  const t = performance.now();
  try {
    const built = build(cfg, quick ? 0 : cfg.detail), ms = performance.now() - t;
    scene = upload(built); old = mode === "neu" ? null : upload(buildOld(cfg));
    const count = [...scene.meshes, ...scene.fills].reduce((n, m) => n + m.n, 0) / 3 + scene.decals.reduce((n, d) => n + d.n, 0) / 3;
    scene.info = quick && cfg.detail ? "Netz wird vereinfacht …" : `${Math.round(count).toLocaleString("de")} Dreiecke · Linien ${(scene.marks.length / 3).toLocaleString("de")} · ${ms.toFixed(0)} ms`;
  } catch (e) { console.error(e); error = "Diese Kombination ließ sich nicht bauen: " + e.message; }
  try { localStorage.setItem("kreuzung3", JSON.stringify(cfg)); } catch { /* privates Fenster */ }
}
const attr = (i, n, stride, off) => { gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, n, gl.FLOAT, false, stride, off); };
const useSurface = s => { gl.bindTexture(gl.TEXTURE_2D, tex[SURFACES[s].tex]); gl.uniform4f(U.band, SURFACES[s].road[0], SURFACES[s].road[1], 0, 0); gl.uniform1f(U.rep, SURFACES[s].repeat); };
function paint(s) {
  if (!s) return;
  const list = m => { useSurface(m.surface); gl.uniform1i(U.kind, 0); gl.uniform4f(U.tint, ...(TINTS[m.name] || [1, 1, 1]), 1); gl.bindBuffer(gl.ARRAY_BUFFER, m.v); attr(0, 2, 20, 0); attr(1, 2, 20, 8); attr(2, 1, 20, 16); gl.disableVertexAttribArray(3); gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, m.i); gl.drawElements(gl.TRIANGLES, m.n, gl.UNSIGNED_INT, 0); };
  s.meshes.forEach(list);
  if (s.fillBuf) { useSurface(s.surface); gl.uniform1i(U.kind, 1); gl.uniform4f(U.tint, .5, .5, .5, 1); gl.bindBuffer(gl.ARRAY_BUFFER, s.fillBuf); attr(0, 2, 32, 0); attr(1, 2, 32, 8); attr(2, 1, 32, 24); attr(3, 4, 32, 16); gl.drawArrays(gl.TRIANGLES, 0, s.fill.length / 8); }
  gl.disableVertexAttribArray(3);
  const repairs = () => {
    s.fills?.forEach(list);
    gl.uniform1i(U.kind, 4); gl.disableVertexAttribArray(2);
    for (const d of s.decals || []) { gl.bindTexture(gl.TEXTURE_2D, tex[d.tex]); gl.bindBuffer(gl.ARRAY_BUFFER, d.v); attr(0, 2, 16, 0); attr(1, 2, 16, 8); gl.drawArrays(gl.TRIANGLES, 0, d.n); }
  };
  if (!cfg.repairOver) repairs();
  if (scene.markBuf && show === "bild") { gl.uniform1i(U.kind, 2); gl.bindBuffer(gl.ARRAY_BUFFER, scene.markBuf); attr(0, 2, 0, 0); gl.disableVertexAttribArray(1); gl.disableVertexAttribArray(2); gl.drawArrays(gl.TRIANGLES, 0, scene.marks.length); }
  if (cfg.repairOver) repairs();
}
function draw() {
  const dpr = devicePixelRatio || 1, W = Math.round(canvas.clientWidth * dpr), H = Math.round(canvas.clientHeight * dpr);
  if (!scene || !W) return;
  for (const c of [canvas, over]) if (c.width !== W || c.height !== H) { c.width = W; c.height = H; }
  const z = view.zoom * dpr; gl.viewport(0, 0, W, H);
  gl.uniform4f(U.view, view.x, view.y, 2 * z / W, 2 * z / H); gl.uniform1i(U.tex, 0); gl.uniform1i(U.noise, 1); gl.uniform1i(U.show, { bild: 0, lagen: 1, netz: 0, uv: 3 }[show]);
  gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, tex.noise); gl.activeTexture(gl.TEXTURE0);
  gl.disable(gl.SCISSOR_TEST); gl.disable(gl.BLEND); gl.bindTexture(gl.TEXTURE_2D, tex.grass); gl.uniform1i(U.kind, 3);
  const w = W / z, h = H / z, bg = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, bg);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1].map((v, i) => i % 2 ? view.y + v * h / 2 : view.x + v * w / 2)), gl.STREAM_DRAW); attr(0, 2, 0, 0); [1, 2, 3].forEach(i => gl.disableVertexAttribArray(i)); gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4); gl.deleteBuffer(bg);
  gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
  const x = Math.round(split * W);
  if (mode === "split") { gl.enable(gl.SCISSOR_TEST); gl.scissor(0, 0, x, H); paint(old); gl.scissor(x, 0, W - x, H); paint(scene); gl.disable(gl.SCISSOR_TEST); }
  else paint(mode === "alt" ? old : scene);
  // Griffe und Netz
  const g = over.getContext("2d"), P = q => [(q[0] - view.x) * z + W / 2, H / 2 - (q[1] - view.y) * z]; g.clearRect(0, 0, W, H);
  if (show === "netz") { const s = mode === "alt" ? old : scene; g.lineWidth = dpr * 0.6; for (const m of [...s.meshes, ...s.fills]) { const t = TINTS[m.name] || [1, 1, 1]; g.strokeStyle = `rgba(${t.map(v => v * 255)},.55)`; g.beginPath(); const v = m.raw.v, ix = m.raw.i; for (let k = 0; k < ix.length; k += 3) { const [a, b, c] = [0, 1, 2].map(o => P([v[ix[k + o] * 5], v[ix[k + o] * 5 + 1]])); g.moveTo(...a); g.lineTo(...b); g.lineTo(...c); g.closePath(); } g.stroke(); } }
  g.font = `600 ${12 * dpr}px "Segoe UI"`; g.textAlign = "center"; g.textBaseline = "middle";
  cfg.arms.forEach((_, i) => { const [a, b] = P(handle(i)); g.beginPath(); g.arc(a, b, 11 * dpr, 0, 7); g.fillStyle = "#7fb241"; g.fill(); g.fillStyle = "#10160a"; g.fillText(i + 1, a, b); });
  $("#bar").style.display = mode === "split" ? "" : "none"; $("#bar").style.left = split * 100 + "%";
  $("#info").textContent = error || scene.info + (cfg.kind === "ring" && mode !== "neu" ? " · Kreisverkehr: „Bisher“ ohne Rundungen" : "");
}
function handle(i) { const r = scene.roads.find(r => r.arm === i); if (r) return r.path.at(cfg.kind === "ring" ? 18 : 27).p; const m = scene.main, k = m.arms.indexOf(i); return m.path.at(scene.centre + (k ? 27 : -27)).p; }

// ------------------------------------------------------------------ Maus
const world = e => { const r = canvas.getBoundingClientRect(); return [(e.clientX - r.left - r.width / 2) / view.zoom + view.x, (r.height / 2 - e.clientY + r.top) / view.zoom + view.y]; };
let drag = null;
canvas.onpointerdown = e => { const q = world(e), i = cfg.arms.findIndex((_, i) => len(sub(handle(i), q)) * view.zoom < 14); drag = i >= 0 ? { arm: i } : { x: e.clientX, y: e.clientY }; canvas.setPointerCapture(e.pointerId); };
canvas.onpointermove = e => {
  if (!drag) { const q = world(e); canvas.style.cursor = scene && cfg.arms.some((_, i) => len(sub(handle(i), q)) * view.zoom < 14) ? "grab" : "move"; return; }
  if (drag.arm != null) { const q = world(e); cfg.arms[drag.arm].angle = Math.round((Math.atan2(q[1], q[0]) / rad + 360) % 360) % 360; change(); return; }
  view.x -= (e.clientX - drag.x) / view.zoom; view.y += (e.clientY - drag.y) / view.zoom; drag.x = e.clientX; drag.y = e.clientY; draw();
};
canvas.onpointerup = canvas.onpointercancel = () => { if (drag?.arm != null) ui(); drag = null; };
canvas.addEventListener("wheel", e => { e.preventDefault(); const a = world(e); view.zoom = clamp(view.zoom * Math.exp(-e.deltaY * 0.0012), 3, 160); const b = world(e); view.x += a[0] - b[0]; view.y += a[1] - b[1]; draw(); }, { passive: false });
const bar = $("#bar"); bar.onpointerdown = e => bar.setPointerCapture(e.pointerId);
bar.onpointermove = e => { if (!bar.hasPointerCapture(e.pointerId)) return; const r = canvas.getBoundingClientRect(); split = clamp((e.clientX - r.left) / r.width, 0.02, 0.98); draw(); };
new ResizeObserver(draw).observe(canvas);

(async () => {
  if (typeof TEXTURES === "undefined") { $("#info").textContent = "textures.js fehlt: erst „py -3.12 research/road_junctions/textures.py“ ausführen."; return; }
  await Promise.all(Object.keys(TEXTURES).map(texture));
  let saved = null; try { saved = JSON.parse(localStorage.getItem("kreuzung3")); } catch { /* egal */ }
  load(saved?.arms ? saved : PRESETS["T-Kreuzung"]); ui(); change();
})();
