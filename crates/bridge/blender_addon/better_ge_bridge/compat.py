"""Unterschiede zwischen den Blender-Versionen (ab 3.6)."""

import math

import bpy
import numpy as np

# Bis 4.0 gelten eigene Normalen nur mit Auto Smooth, und Blender berechnet die Normalen der Ecken nur auf Anforderung.
AUTO_SMOOTH = bpy.app.version < (4, 1, 0)


def set_corner_normals(me, normals):
    if AUTO_SMOOTH:
        me.use_auto_smooth = True
        me.auto_smooth_angle = math.pi
    me.normals_split_custom_set(normals)


def corner_normals(me):
    """Normalen aller Ecken, wie Blender sie anzeigt (n x 3)."""
    out = np.empty(len(me.loops) * 3, np.float32)
    if AUTO_SMOOTH:
        me.calc_normals_split()
        me.loops.foreach_get("normal", out)
        me.free_normals_split()
    else:
        me.corner_normals.foreach_get("vector", out)
    return out.reshape(-1, 3)


def group_sockets(ng):
    """Ein Geometrie-Eingang und -Ausgang für eine Node-Gruppe."""
    if bpy.app.version >= (4, 0, 0):
        ng.interface.new_socket("Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
        ng.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    else:
        ng.inputs.new("NodeSocketGeometry", "Geometry")
        ng.outputs.new("NodeSocketGeometry", "Geometry")


def socket(sockets, name):
    """Anschluss nach Name: Ältere Nodes haben je Datentyp einen gleichnamigen, nur der passende ist eingeschaltet."""
    return next(s for s in sockets if s.name == name and s.enabled)


def capture_vector(cap):
    """Stellt „Capture Attribute“ auf einen Vektor. Liefert (Eingang, Ausgang)."""
    if hasattr(cap, "capture_items"):
        cap.capture_items.new("VECTOR", "P")
        return cap.inputs["P"], cap.outputs["P"]
    cap.data_type = "FLOAT_VECTOR"
    return socket(cap.inputs, "Value"), next(s for s in cap.outputs if s.enabled and s.type == "VECTOR")
