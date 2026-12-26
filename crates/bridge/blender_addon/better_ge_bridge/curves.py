"""Splines: GIANTS-Spline <-> Blender-Kurve.

Die Punkte der Blender-Kurve sind genau die Control Vertices der i3d.shapes: kubisch = NURBS (Ordnung 4), linear = Poly.
Offene kubische GIANTS-Splines beginnen und enden im ersten bzw. letzten CV mit Krümmung 0; das kann eine NURBS mit
denselben Punkten nicht. Ein Geometry-Nodes-Modifier zeigt deshalb die echte Kurve (als gleichwertige Bézierkurve); er wird
nicht übertragen.
"""

import bpy
import numpy as np

from . import compat

GROUP = "Better GE Spline"
MODIFIER = "Better GE Spline"


def make_curve(name, co):
    cu = bpy.data.curves.new(name, "CURVE")
    cu.dimensions = "3D"
    cu.resolution_u = 12
    cubic = co["kind"] == "cubic"
    sp = cu.splines.new("NURBS" if cubic else "POLY")
    n = len(co["points"])
    sp.points.add(n - 1)
    xyzw = np.ones((n, 4), np.float32)
    xyzw[:, :3] = np.array(co["points"], np.float32)
    sp.points.foreach_set("co", xyzw.ravel())
    sp.use_cyclic_u = co["closed"]
    if cubic:
        sp.use_endpoint_u = not co["closed"]
        sp.order_u = 4
    cu["bge_uid"] = co["uid"]
    cu["bge_name"] = co["name"]
    cu["bge_bl_name"] = cu.name
    cu["bge_shape_id"] = co["shape_id"]
    return cu


def preview_group():
    """Geometry-Nodes-Gruppe: CVs -> Bézierkurve der uniformen kubischen B-Spline.

    Punkt = (P[i-1] + 4 P[i] + P[i+1]) / 6, Griffe = (2 P[i] + P[i±1]) / 3; an offenen Enden Punkt = P[i]."""
    ng = bpy.data.node_groups.get(GROUP)
    if ng is not None:
        return ng
    ng = bpy.data.node_groups.new(GROUP, "GeometryNodeTree")
    try:
        _build_preview(ng)
    except Exception:
        bpy.data.node_groups.remove(ng)
        raise
    return ng


def _build_preview(ng):
    compat.group_sockets(ng)
    new, link = ng.nodes.new, ng.links.new

    def vec(op, a, b=None, scale=None):
        n = new("ShaderNodeVectorMath")
        n.operation = op
        link(a, n.inputs[0])
        if b is not None:
            link(b, n.inputs[1])
        if scale is not None:
            n.inputs["Scale"].default_value = scale
        return n.outputs[0]

    start = new("NodeGroupInput")
    poly = new("GeometryNodeCurveSplineType")
    poly.spline_type = "POLY"
    link(start.outputs[0], poly.inputs["Curve"])
    cap = new("GeometryNodeCaptureAttribute")
    cap.domain = "POINT"
    p_in, p = compat.capture_vector(cap)
    # nach Namen: Blender 5.3 hat hier einen Eingang mehr (Selection)
    link(poly.outputs[0], cap.inputs["Geometry"])
    link(new("GeometryNodeInputPosition").outputs[0], p_in)

    def neighbour(offset):
        o = new("GeometryNodeOffsetPointInCurve")
        o.inputs["Offset"].default_value = offset
        at = new("GeometryNodeFieldAtIndex")
        at.domain = "POINT"
        at.data_type = "FLOAT_VECTOR"
        link(o.outputs["Point Index"], at.inputs["Index"])
        link(p, compat.socket(at.inputs, "Value"))
        return o.outputs["Is Valid Offset"], compat.socket(at.outputs, "Value")

    (ok_prev, prev), (ok_next, nxt) = neighbour(-1), neighbour(1)
    both = new("FunctionNodeBooleanMath")
    both.operation = "AND"
    link(ok_prev, both.inputs[0])
    link(ok_next, both.inputs[1])

    def pick(cond, yes, no):
        s = new("GeometryNodeSwitch")
        s.input_type = "VECTOR"
        link(cond, compat.socket(s.inputs, "Switch"))
        link(no, compat.socket(s.inputs, "False"))
        link(yes, compat.socket(s.inputs, "True"))
        return compat.socket(s.outputs, "Output")

    point = pick(both.outputs[0], vec("SCALE", vec("ADD", vec("ADD", prev, nxt), vec("SCALE", p, scale=4.0)), scale=1.0 / 6.0), p)
    two = vec("SCALE", p, scale=2.0)
    left = pick(ok_prev, vec("SCALE", vec("ADD", two, prev), scale=1.0 / 3.0), p)
    right = pick(ok_next, vec("SCALE", vec("ADD", two, nxt), scale=1.0 / 3.0), p)

    bez = new("GeometryNodeCurveSplineType")
    bez.spline_type = "BEZIER"
    link(cap.outputs["Geometry"], bez.inputs["Curve"])
    free = new("GeometryNodeCurveSetHandles")
    free.handle_type = "FREE"
    free.mode = {"LEFT", "RIGHT"}
    link(bez.outputs[0], free.inputs["Curve"])
    geo = free.outputs[0]
    pos = new("GeometryNodeSetPosition")
    link(geo, pos.inputs["Geometry"])
    link(point, pos.inputs["Position"])
    geo = pos.outputs[0]
    for mode, value in (("LEFT", left), ("RIGHT", right)):
        h = new("GeometryNodeSetCurveHandlePositions")
        h.mode = mode
        link(geo, h.inputs["Curve"])
        link(value, h.inputs["Position"])
        geo = h.outputs[0]
    link(geo, new("NodeGroupOutput").inputs[0])
    for i, n in enumerate(ng.nodes):
        n.location = (180 * (i % 8), -220 * (i // 8))


def has_preview(ob):
    return any(m.type == "NODES" and m.node_group and m.node_group.name.startswith(GROUP) for m in ob.modifiers)


def add_preview(ob):
    """Zeigt eine kubische Kurve, wie der GIANTS Editor sie auswertet."""
    if has_preview(ob):
        return
    try:
        ng = preview_group()
        m = ob.modifiers.new(MODIFIER, "NODES")
        m.node_group = ng
        m.show_expanded = False
    except Exception as e:  # andere Node-Schnittstelle: NURBS als Näherung
        print("Better GE: spline preview not possible: %s" % e)


def sync_preview(ob):
    """Modifier nur bei NURBS zeigen (in Poly/Bézier umgeschaltete Kurven sind schon exakt bzw. werden umgerechnet)."""
    nurbs = bool(ob.data.splines) and ob.data.splines[0].type == "NURBS"
    for m in ob.modifiers:
        if m.type == "NODES" and m.node_group and m.node_group.name.startswith(GROUP) and m.show_viewport != nurbs:
            m.show_viewport = nurbs


def is_solid(cu):
    """Kurve mit Volumen (Bevel/Extrude): neue Kurven dieser Art werden zu Meshes."""
    return cu.bevel_depth > 0.0 or cu.extrude > 0.0 or cu.bevel_object is not None or cu.bevel_mode == "PROFILE"


def _get(points, attr, comps):
    a = np.empty(len(points) * comps, np.float32)
    points.foreach_get(attr, a)
    return a.reshape(-1, comps)[:, :3].tolist()


def collect(cu, warn):
    """Erste Spline der Kurve für das Rückpaket (ohne uid/Name)."""
    if not cu.splines:
        return {"kind": "cubic", "closed": False, "points": []}
    if len(cu.splines) > 1:
        warn("Curve %s: contains %d splines, GIANTS stores one per object – only the first one is used (separate with P in Blender)" % (cu.name, len(cu.splines)))
    sp = cu.splines[0]
    out = {"closed": bool(sp.use_cyclic_u)}
    if sp.type == "BEZIER":
        pts = sp.bezier_points
        out.update(kind="bezier", points=_get(pts, "co", 3), left=_get(pts, "handle_left", 3), right=_get(pts, "handle_right", 3))
        return out
    out.update(kind="linear" if sp.type == "POLY" else "cubic", points=_get(sp.points, "co", 4))
    if sp.type == "NURBS" and any(abs(p.co[3] - 1.0) > 1e-6 for p in sp.points):
        warn("Curve %s: the GIANTS Engine has no NURBS weights, ignored" % cu.name)
    return out
