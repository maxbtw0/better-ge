"""Lichter und Kameras: GIANTS-Attribute <-> Blender-Eigenschaften.

Die hier genannten Attribute gibt es in Blender nicht als ge_-Property, sondern nur als echte Licht-/Kamera-Eigenschaft.
Beim Aufbau merkt sich das Objekt (`bge_native`) zu jedem Attribut den GIANTS-Wert und den zugehörigen Blender-Wert, wie
ihn Blender zurückliest. Beim Senden gilt: Blender-Wert unverändert = GIANTS-Wert unverändert (kein Rundungsfehler, keine
Grenzen wie 172,8 Grad Sichtfeld), sonst wird umgerechnet. Eine von Hand angelegte ge_-Property hat Vorrang.
"""

import json
import math

import bpy

LIGHT_ATTRS = ("type", "color", "range", "coneAngle", "castShadowMap", "emitDiffuse", "emitSpecular")
CAMERA_ATTRS = ("fov", "nearClip", "farClip", "orthographicHeight")
TO_BLENDER = {"point": "POINT", "spot": "SPOT", "directional": "SUN", "ambient": "POINT"}
TO_GIANTS = {"POINT": "point", "SPOT": "spot", "SUN": "directional", "AREA": "spot"}
CAMERA_DEFAULTS = {"fov": 60.0, "nearClip": 0.01, "farClip": 1000.0, "orthographicHeight": 1.0}
# dropOff läuft im Basegame von 0 bis 12 (GE-Standard 5): Anzeige als weicher Rand
BLEND_PER_DROPOFF = 0.2


def native_names(tag):
    return {"Light": LIGHT_ATTRS, "Camera": CAMERA_ATTRS}.get(tag, ())


def reference_energy(kind, rng):
    """Blender-Leistung, die der GIANTS-Farbe 1 entspricht (GIANTS-Lichter haben keine Leistung, nur Farbe und
    Reichweite): Beleuchtungsstärke auf einem Viertel der Reichweite."""
    return 1.0 if kind == "SUN" else 2.5 * max(rng, 0.1) ** 2


def _energy(li):
    return li.energy * 2.0 ** getattr(li, "exposure", 0.0)


# ------------------------------------------------------------------ Aufbau


def make_light(name, attrs):
    kind = TO_BLENDER.get(str(attrs.get("type", "point")), "POINT")
    li = bpy.data.lights.new(name, kind)
    rng = max(_num(attrs.get("range"), 500.0), 0.0)
    li.color = [max(float(x), 0.0) for x in (attrs.get("color") or [1.0, 1.0, 1.0])][:3]
    li.energy = reference_energy(kind, rng)
    li.use_custom_distance = True
    li.cutoff_distance = rng
    li.shadow_soft_size = 0.0
    li.use_shadow = attrs.get("castShadowMap") is True
    li.diffuse_factor = 0.0 if attrs.get("emitDiffuse") is False else 1.0
    li.specular_factor = 0.0 if attrs.get("emitSpecular") is False else 1.0
    if kind == "SPOT":
        li.spot_size = math.radians(_num(attrs.get("coneAngle"), 60.0))
        li.spot_blend = min(max(_num(attrs.get("dropOff"), 5.0) * BLEND_PER_DROPOFF, 0.0), 1.0)
    return li


def make_camera(name, attrs):
    cam = bpy.data.cameras.new(name)
    val = {k: _num(attrs.get(k), d) for k, d in CAMERA_DEFAULTS.items()}
    cam.sensor_fit = "VERTICAL"  # GIANTS: fov = vertikales Sichtfeld
    cam.angle_y = math.radians(val["fov"])
    cam.clip_start = val["nearClip"]
    cam.clip_end = val["farClip"]
    cam.ortho_scale = val["orthographicHeight"]
    if str(attrs.get("orthographic", "")).lower() == "true":
        cam.type = "ORTHO"
    cam.display_size = 0.5
    return cam


def _num(v, default):
    try:
        return float(v)
    except (TypeError, ValueError):
        return default


def remember(ob, attrs):
    """GIANTS-Werte und Blender-Stand zu jedem nativen Attribut merken (`attrs`: Name -> Wert aus dem Paket)."""
    cur = read(ob, bpy.context.scene)
    base = {"attrs": {k: {"v": attrs.get(k), "n": cur[k][0] if k in cur else None} for k in native_names(ob["bge_tag"])}}
    if ob.type == "LIGHT":
        base["energy"] = _energy(ob.data)
        if ob.data.type == "SPOT":
            base["blend"] = ob.data.spot_blend
            base["dropOff"] = attrs.get("dropOff")
    ob["bge_native"] = json.dumps(base)


# ------------------------------------------------------------------ Rückweg


def vertical_fov(cam, scene):
    """Sichtbares vertikales Sichtfeld in Grad (je nach Sensor-Einpassung abhängig vom Seitenverhältnis)."""
    if cam.sensor_fit == "VERTICAL":
        height = cam.sensor_height
    else:
        r = scene.render
        aspect = (r.resolution_x * r.pixel_aspect_x) / max(r.resolution_y * r.pixel_aspect_y, 1e-6)
        wide = cam.sensor_fit == "HORIZONTAL" or aspect >= 1.0
        height = cam.sensor_width / aspect if wide else cam.sensor_width
    return math.degrees(2.0 * math.atan(height / (2.0 * cam.lens)))


def _base(ob):
    try:
        return json.loads(ob.get("bge_native", "{}"))
    except ValueError:
        return {}


def read(ob, scene):
    """Name -> (Blender-Stand zum Vergleichen, GIANTS-Wert)."""
    d = ob.data
    if ob.type == "CAMERA":
        fov = vertical_fov(d, scene)
        return {
            "fov": (fov, fov),
            "nearClip": (d.clip_start, d.clip_start),
            "farClip": (d.clip_end, d.clip_end),
            "orthographicHeight": (d.ortho_scale, d.ortho_scale),
        }
    ref = _base(ob).get("energy")
    energy = _energy(d)
    if d.use_custom_distance:
        rng = d.cutoff_distance
    elif d.type == "SUN":
        rng = 500.0
    else:  # neue Blender-Lichter: Reichweite aus der Leistung
        rng = math.sqrt(max(energy, 0.0) / 2.5)
    factor = energy / ref if ref else max(energy, 0.0) / reference_energy(d.type, rng)
    color = [c * factor for c in d.color]
    out = {
        "type": (d.type, TO_GIANTS.get(d.type, "point")),
        "color": ([*d.color, energy], color),
        "range": ([bool(d.use_custom_distance), rng], rng),
        "castShadowMap": (bool(d.use_shadow), bool(d.use_shadow)),
        "emitDiffuse": (d.diffuse_factor, d.diffuse_factor > 0.0),
        "emitSpecular": (d.specular_factor, d.specular_factor > 0.0),
    }
    if d.type == "SPOT":
        out["coneAngle"] = (d.spot_size, math.degrees(d.spot_size))
    elif d.type == "AREA":
        out["coneAngle"] = (None, 120.0)
    return out


def collect(ob, scene, explicit):
    """GIANTS-Werte der nativen Attribute. `explicit`: vorhandene ge_-Properties (haben Vorrang)."""
    base = _base(ob)
    known = base.get("attrs", {})
    cur = read(ob, scene)
    out = {}
    for name, (native, value) in cur.items():
        b = known.get(name)
        if b is not None and b["n"] == native:
            value = b["v"]
        if value is not None:
            out[name] = value
    for name, b in known.items():
        if name not in cur and b["v"] is not None:
            out[name] = b["v"]
    out.update(explicit)
    # dropOff steht als ge_dropOff am Objekt; der weiche Rand in Blender zeigt ihn nur an, außer er wird dort geändert
    if ob.type == "LIGHT" and ob.data.type == "SPOT" and ob.data.spot_blend != base.get("blend"):
        if explicit.get("dropOff") == base.get("dropOff"):
            out["dropOff"] = ob.data.spot_blend / BLEND_PER_DROPOFF
    return out


def warnings(ob):
    out = []
    if ob.type == "LIGHT" and ob.data.type == "AREA":
        out.append("%s: Flächenlichter gibt es in der GIANTS Engine nicht, wird zum Spot mit 120 Grad" % ob.name)
    if ob.type == "CAMERA" and ob.data.type == "PANO":
        out.append("%s: Panorama-Kameras gibt es in der GIANTS Engine nicht, wird perspektivisch" % ob.name)
    return out


def draw(layout, ob):
    d = ob.data
    box = layout.box()
    col = box.column(align=True)
    if ob.type == "CAMERA":
        box_label = [("lens", "Brennweite"), ("clip_start", "Near Clip"), ("clip_end", "Far Clip"), ("ortho_scale", "Ortho. Höhe")]
        col.label(text="Sichtfeld (vertikal): %.4g Grad" % vertical_fov(d, bpy.context.scene))
    else:
        box_label = [("type", "Typ"), ("color", "Farbe"), ("energy", "Leistung (skaliert die Farbe)"), ("cutoff_distance", "Reichweite")]
        if d.type == "SPOT":
            box_label += [("spot_size", "Kegelwinkel")]
        box_label += [("use_shadow", "Cast Shadow Map"), ("diffuse_factor", "Diffuse"), ("specular_factor", "Specular")]
    for prop, label in box_label:
        col.prop(d, prop, text=label)
