"""Zustand der Blender-Szene einsammeln und als Rückpaket an Better GE schicken."""

import json
import math
import os
import uuid

import bpy
import numpy as np

from . import curves, native
from . import package_io as pio

# Objekttypen ohne Entsprechung, die als Mesh übertragen werden
TO_MESH = {"FONT", "SURFACE", "META"}
OWN_MODIFIERS = {"Better GE Bones"}


def _new_uid():
    return "b" + uuid.uuid4().hex[:16]


def ensure_uids(items):
    """Eindeutige uids: Duplikate (Strg+D kopiert die Properties) bekommen eine neue uid; das Original erkennt man
    am unveränderten Blender-Namen. `bge_src` merkt sich die Vorlagen einer Kopie (nächste zuerst). Umbenennen übernimmt
    den neuen Namen."""
    seen = set()
    for it in sorted(items, key=lambda x: (x.get("bge_bl_name") != x.name, x.name)):
        u = it.get("bge_uid")
        if not u or u in seen:
            if u:
                it["bge_src"] = ";".join([u] + [x for x in sources(it) if x != u])
            u = _new_uid()
            it["bge_uid"] = u
            it["bge_name"] = it.name
        seen.add(u)
        if it.get("bge_bl_name") != it.name:
            it["bge_name"] = it.name
            it["bge_bl_name"] = it.name


def sources(idb):
    return [x for x in str(idb.get("bge_src", "")).split(";") if x]


def giants_name(idb):
    if idb.get("bge_bl_name") == idb.name and "bge_name" in idb:
        return idb["bge_name"]
    return idb.name


def find_root(scene):
    for ob in scene.objects:
        if ob.get("bge_uid") == "root":
            return ob
    return None


def package_collection(scene):
    for c in bpy.data.collections:
        if c.get("bge_collection") and scene.user_of_id(c):
            return c
    return None


def _all_objects(coll):
    out = set(coll.objects)
    for c in coll.children:
        out |= _all_objects(c)
    return out


def data_kind(ob):
    """mesh, curve (GIANTS-Spline), solid (wird zu einem Mesh umgerechnet), light, camera, empty oder None."""
    if ob.type == "CURVE":
        own = str(ob.data.get("bge_uid", "")).startswith("s")
        return "curve" if own or not curves.is_solid(ob.data) else "solid"
    if ob.type in TO_MESH:
        return "solid"
    return {"MESH": "mesh", "LIGHT": "light", "CAMERA": "camera", "EMPTY": "empty"}.get(ob.type)


def object_tag(ob):
    k = data_kind(ob)
    if k == "empty":
        return ob.get("bge_tag") or "TransformGroup"
    return {"light": "Light", "camera": "Camera"}.get(k, "Shape")


def scene_objects(scene, root, warn):
    """Objekte, die zu Better GE gehören: Nachfahren der Wurzel und alles in der Paket-Sammlung."""
    objs = set(root.children_recursive) if root else set()
    coll = package_collection(scene)
    if coll is not None:
        objs |= _all_objects(coll)
    out = []
    for ob in objs:
        if ob.name not in scene.objects or ob.get("bge_uid") == "root" or ob.get("bge_proxy") or ob.get("bge_role") == "armature":
            continue
        if data_kind(ob) is None:
            warn("%s: Blender-Objekte vom Typ %s kennt die GIANTS Engine nicht, nicht übertragen" % (ob.name, ob.type))
            continue
        out.append(ob)
    return out


def _value(v):
    if hasattr(v, "to_list"):
        return v.to_list()
    if hasattr(v, "__len__") and not isinstance(v, str):
        return [float(x) for x in v]
    if isinstance(v, bool):
        return v
    if isinstance(v, int):
        return v
    if isinstance(v, float):
        return v
    return str(v)


def _is_identity(m):
    return all(abs(m[i][j] - (1.0 if i == j else 0.0)) < 1e-6 for i in range(4) for j in range(4))


def _bge_parent(ob, members, root):
    p = ob.parent
    while p is not None and p is not root and p not in members and not p.get("bge_proxy"):
        p = p.parent
    return p or root


def collect_user_attrs(ob):
    types = json.loads(ob.get("bge_user_types", "{}"))
    out = []
    for k in ob.keys():
        if k.startswith("geu_"):
            v = _value(ob[k])
            guess = "boolean" if isinstance(v, bool) else "integer" if isinstance(v, int) else "float" if isinstance(v, float) else "string"
            out.append([k[4:], types.get(k[4:], guess), v])
    return out + json.loads(ob.get("bge_user_extra", "[]"))


def collect_object(ob, members, root, scene):
    p = _bge_parent(ob, members, root)
    puid = None if p is root else p.get("bge_uid")
    m = p.matrix_world.inverted_safe() @ ob.matrix_world
    if ob.parent is p and _is_identity(ob.matrix_parent_inverse) and ob.rotation_mode == "XYZ":
        loc, rot, sca = list(ob.location), [math.degrees(x) for x in ob.rotation_euler], list(ob.scale)
    else:
        l, q, s = m.decompose()
        e = q.to_euler("XYZ", ob.matrix_basis.to_euler("XYZ"))
        loc, rot, sca = list(l), [math.degrees(x) for x in e], list(s)
    attrs = {k[3:]: _value(ob[k]) for k in ob.keys() if k.startswith("ge_")}
    kind = data_kind(ob)
    if kind in {"light", "camera"}:
        attrs = native.collect(ob, scene, attrs)
    geo = kind in {"mesh", "solid"}
    o = {
        "uid": ob["bge_uid"],
        "sources": sources(ob),
        "tag": object_tag(ob),
        "name": giants_name(ob),
        "parent": puid,
        "matrix": [m[r][c] for c in range(4) for r in range(4)],
        "translation": loc,
        "rotation": rot,
        "scale": sca,
        "attrs": attrs,
        "user_attrs": collect_user_attrs(ob),
        "mesh": ob.data.get("bge_uid") if geo else None,
        "curve": ob.data.get("bge_uid") if kind == "curve" else None,
        "materials": [s.material.get("bge_uid") if s.material else None for s in ob.material_slots] if geo else [],
    }
    return o


def collect_material(mat):
    giants = "ge_shader" in mat
    params, textures, maps, attrs = [], [], [], []
    for k in mat.keys():
        v = mat[k]
        if k.startswith("ge_p_"):
            vals = v.to_list() if hasattr(v, "to_list") else ([float(v)] if isinstance(v, (int, float)) else [float(x) for x in str(v).split()])
            params.append([k[5:], [float(x) for x in vals]])
        elif k.startswith("ge_t_"):
            textures.append([k[5:], str(v)])
        elif k.startswith("ge_m_"):
            maps.append([k[5:], str(v)])
        elif k.startswith("ge_a_"):
            attrs.append([k[5:], str(v)])
    col = list(mat.diffuse_color)
    return {
        "uid": mat["bge_uid"],
        "name": giants_name(mat),
        "giants": giants,
        "shader": (mat.get("ge_shader") or None) if giants else None,
        "variation": (mat.get("ge_variation") or None) if giants else None,
        "params": params,
        "textures": textures,
        "custom_maps": maps,
        "attrs": attrs,
        "slot_name": str(mat["ge_slot"]) if "ge_slot" in mat else None,
        "base_color": col,
    }


def collect_mesh(me, ob, bw):
    """Ecken der Dreiecke (loop_triangles) mit GIANTS-Vertex, Normale, UVs, Farbe, Generic; Gewichte je Vertex."""
    lt = me.loop_triangles
    T = len(lt)
    tl = np.empty(T * 3, np.int32)
    lt.foreach_get("loops", tl)
    tm = np.empty(T, np.int32)
    lt.foreach_get("material_index", tm)
    L = len(me.loops)
    lv = np.empty(L, np.int32)
    me.loops.foreach_get("vertex_index", lv)
    cv = lv[tl]
    V = len(me.vertices)
    co = np.empty(V * 3, np.float32)
    me.vertices.foreach_get("co", co)
    bw.f32("verts", co.reshape(-1, 3))
    bw.i32("corner_vert", cv)
    bw.i32("tri_slot", tm)
    a = me.attributes.get("bge_vid")
    if a is not None and a.domain == "CORNER" and a.data_type == "INT":
        vid = np.empty(L, np.int32)
        a.data.foreach_get("value", vid)
        bw.i32("corner_vid", vid[tl])
    else:
        bw.i32("corner_vid", np.zeros(T * 3, np.int32))
    cn = np.empty(L * 3, np.float32)
    me.corner_normals.foreach_get("vector", cn)
    cn = cn.reshape(-1, 3)
    bw.f32("corner_normal", cn[tl])
    na = me.attributes.get("bge_nrm")
    if na is not None and na.domain == "CORNER" and na.data_type == "FLOAT_VECTOR":
        d = np.empty(L * 3, np.float32)
        na.data.foreach_get("vector", d)
        same = np.abs(d.reshape(-1, 3) - cn).max(axis=1) < 1e-4
        bw.i32("corner_normal_same", same[tl].astype(np.int32))
    uv_names = []
    for i, layer in enumerate(me.uv_layers):
        if i >= 4:
            break
        d = np.empty(L * 2, np.float32)
        layer.data.foreach_get("uv", d)
        bw.f32("corner_uv%d" % i, d.reshape(-1, 2)[tl])
        uv_names.append(layer.name)
    has_color = False
    ca = me.color_attributes.get("Color")
    if ca is not None and ca.domain in {"CORNER", "POINT"}:
        n = L if ca.domain == "CORNER" else V
        d = np.empty(n * 4, np.float32)
        ca.data.foreach_get("color", d)
        d = d.reshape(-1, 4)
        bw.f32("corner_color", d[tl] if ca.domain == "CORNER" else d[cv])
        has_color = True
    has_generic = False
    ga = me.attributes.get("bge_generic")
    if ga is not None and ga.domain == "CORNER" and ga.data_type == "FLOAT":
        d = np.empty(L, np.float32)
        ga.data.foreach_get("value", d)
        bw.f32("corner_generic", d[tl])
        has_generic = True
    groups = []
    if ob is not None and len(ob.vertex_groups):
        bones = json.loads(ob.get("bge_bones", "{}"))
        groups = [[g.name, bones.get(g.name)] for g in ob.vertex_groups]
        counts = np.zeros(V, np.int32)
        gi, gw = [], []
        for v in me.vertices:
            gs = v.groups
            counts[v.index] = len(gs)
            for g in gs:
                gi.append(g.group)
                gw.append(g.weight)
        bw.i32("vg_count", counts)
        bw.i32("vg_group", np.array(gi, np.int32))
        bw.f32("vg_weight", np.array(gw, np.float32))
    return T, V, uv_names, has_color, has_generic, groups


def check_losses(ob, kind, warn):
    """Was Blender zeigt, aber nicht übertragen wird."""
    for w in native.warnings(ob):
        warn(w)
    if kind == "mesh":
        mods = [m.name for m in ob.modifiers if m.show_viewport and m.name not in OWN_MODIFIERS]
        if mods:
            warn("%s: Modifier nicht angewendet, gesendet wird das Basis-Mesh (%s)" % (ob.name, ", ".join(mods)))
        if ob.data.shape_keys is not None:
            warn("%s: Shape Keys gibt es in der i3d nicht, gesendet wird die Basis" % ob.name)


def send(context):
    scene = context.scene
    pkg = scene.get("bge_package")
    if not pkg:
        raise RuntimeError("Keine Better-GE-Sitzung in dieser Szene")
    man = pio.read_manifest(pkg)
    if context.mode != "OBJECT":
        for ob in context.objects_in_mode:
            ob.update_from_editmode()
    context.view_layer.update()
    root = find_root(scene)
    warnings = []

    def warn(text):
        if text not in warnings:
            warnings.append(text)

    objs = scene_objects(scene, root, warn)
    members = set(objs)
    ensure_uids(objs)
    meshes, curve_data = {}, {}
    for ob in objs:
        kind = data_kind(ob)
        check_losses(ob, kind, warn)
        if kind == "curve":
            curves.sync_preview(ob)
            curve_data.setdefault(ob.data, ob)
        if kind in {"mesh", "solid"}:
            cur = meshes.get(ob.data)
            if cur is None or (not cur.get("bge_uid", "").startswith("n") and ob.get("bge_uid", "").startswith("n")):
                meshes[ob.data] = ob
    ensure_uids(list(meshes.keys()))
    ensure_uids(list(curve_data.keys()))
    mats = {s.material for ob in objs if data_kind(ob) in {"mesh", "solid"} for s in ob.material_slots if s.material}
    ensure_uids(list(mats))
    out = {
        "format": pio.FORMAT,
        "session": man["session"],
        "seq": pio.next_seq(man["return_dir"]),
        "objects": [],
        "meshes": [],
        "curves": [],
        "warnings": warnings,
        "materials": [],
        "merge_materials": bool(getattr(scene, "bge_merge_materials", False)),
    }
    for ob in sorted(objs, key=lambda o: (_depth(o), o.name)):
        out["objects"].append(collect_object(ob, members, root, scene))
    bins = {}
    for i, (me, ob) in enumerate(meshes.items()):
        bw = pio.BinWriter()
        if data_kind(ob) == "solid":
            tmp = bpy.data.meshes.new_from_object(ob.evaluated_get(context.evaluated_depsgraph_get()))
            T, V, uv_names, has_color, has_generic, groups = collect_mesh(tmp, None, bw)
            bpy.data.meshes.remove(tmp)
        else:
            T, V, uv_names, has_color, has_generic, groups = collect_mesh(me, ob, bw)
        fname = "mesh_%d.bin" % i
        bins[fname] = bw
        out["meshes"].append(
            {
                "uid": me["bge_uid"],
                "sources": sources(me),
                "name": giants_name(me),
                "file": fname,
                "num_verts": V,
                "num_tris": T,
                "uv_names": uv_names,
                "has_color": has_color,
                "has_generic": has_generic,
                "groups": groups,
                "sections": bw.sections,
            }
        )
    for cu in sorted(curve_data, key=lambda c: c.name):
        out["curves"].append({"uid": cu["bge_uid"], "sources": sources(cu), "name": giants_name(cu), **curves.collect(cu, warn)})
    for mat in sorted(mats, key=lambda m: m.name):
        out["materials"].append(collect_material(mat))
    d = pio.write_return(man["return_dir"], out, bins)
    return out["seq"], d, len(out["objects"]), len(out["meshes"])


def _depth(ob):
    d = 0
    p = ob.parent
    while p is not None:
        d += 1
        p = p.parent
    return d
