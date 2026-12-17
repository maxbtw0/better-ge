"""Szene aus einem Better-GE-Paket aufbauen."""

import json
import math
import os

import bpy
import numpy as np
from mathutils import Matrix

from . import curves, native
from . import package_io as pio

ROOT_NAME = "BetterGE"
MAX_NAME = 63


def short(name):
    return name[:MAX_NAME] if name else "node"


def cols_to_matrix(c):
    return Matrix(((c[0], c[4], c[8], c[12]), (c[1], c[5], c[9], c[13]), (c[2], c[6], c[10], c[14]), (c[3], c[7], c[11], c[15])))


def set_attr_props(idb, attrs, skip=()):
    for a in attrs:
        if a["name"] in skip:
            continue
        key = "ge_" + a["name"]
        v = a["value"]
        kind = a["kind"]
        try:
            if kind == "bool":
                idb[key] = bool(v)
            elif kind == "int":
                iv = int(v)
                idb[key] = iv if -2**31 <= iv < 2**31 else float(iv)
            elif kind == "float":
                idb[key] = float(v)
            elif kind == "color":
                idb[key] = [float(x) for x in v]
            else:
                idb[key] = "" if v is None else str(v)
        except Exception as e:  # unlesbare Werte roh behalten
            print("Better GE: Attribut %s: %s" % (a["name"], e))
            idb[key] = str(v)


def set_user_props(ob, user_attrs):
    """Benutzerattribute als geu_<name>; Typen in bge_user_types, nicht speicherbare (Name zu lang) in bge_user_extra."""
    types, extra = {}, []
    for name, kind, value in user_attrs:
        v = value
        try:
            if kind == "boolean":
                v = value.strip() == "true"
            elif kind == "integer" and -2**31 <= int(value) < 2**31:
                v = int(value)
            elif kind == "float":
                v = float(value)
        except ValueError:
            v = value
        try:
            ob["geu_" + name] = v
            types[name] = kind
        except Exception:
            extra.append([name, kind, value])
    if types:
        ob["bge_user_types"] = json.dumps(types)
    if extra:
        ob["bge_user_extra"] = json.dumps(extra)


def find_material(uid):
    for m in bpy.data.materials:
        if m.get("bge_uid") == uid and m.get("bge_bl_name") == m.name:
            return m
    return None


def make_material(mo):
    """Blender-Material mit GIANTS-Daten (ge_*) und einer Viewport-Näherung (Principled BSDF)."""
    mat = bpy.data.materials.new(short(mo["name"]))
    mat["bge_uid"] = mo["uid"]
    mat["bge_name"] = mo["name"]
    mat["bge_bl_name"] = mat.name
    mat["bge_material_id"] = mo["material_id"]
    mat["ge_shader"] = mo.get("shader") or ""
    mat["ge_variation"] = mo.get("variation") or ""
    mat["ge_slot"] = mo.get("slot_name") or ""
    for name, val in mo["params"]:
        vals = [float(x) for x in val.split()] or [0.0]
        mat["ge_p_" + name] = vals
    for t in mo["textures"]:
        mat["ge_t_" + t["slot"]] = t["filename"]
    for t in mo["custom_maps"]:
        mat["ge_m_" + t["slot"]] = t["filename"]
    for k, v in mo["attrs"]:
        mat["ge_a_" + k] = v
    setup_viewport(mat, mo)
    return mat


def _image(path, non_color=False):
    if not path or not os.path.isfile(path):
        return None
    try:
        img = bpy.data.images.load(path, check_existing=True)
        if non_color:
            img.colorspace_settings.name = "Non-Color"
        return img
    except Exception as e:
        print("Better GE: Textur %s nicht ladbar: %s" % (path, e))
        return None


def setup_viewport(mat, mo):
    if getattr(mat, "node_tree", None) is None and hasattr(mat, "use_nodes"):
        mat.use_nodes = True
    nt = mat.node_tree
    if nt is None:
        return
    bsdf = next((n for n in nt.nodes if n.type == "BSDF_PRINCIPLED"), None)
    if bsdf is None:
        return
    tex = {t["slot"]: t for t in mo["textures"]}
    attrs = dict(mo["attrs"])
    params = {k: [float(x) for x in v.split()] for k, v in mo["params"]}
    color = None
    if "colorScale" in params and len(params["colorScale"]) >= 3:
        color = params["colorScale"][:3] + [1.0]
    elif "diffuseColor" in attrs:
        c = [float(x) for x in attrs["diffuseColor"].split()]
        color = (c + [1.0] * 4)[:4]
    if color:
        bsdf.inputs["Base Color"].default_value = color
        mat.diffuse_color = color
    img = _image(tex.get("Texture", {}).get("path"))
    if img:
        n = nt.nodes.new("ShaderNodeTexImage")
        n.image = img
        n.location = (-500, 300)
        nt.links.new(n.outputs["Color"], bsdf.inputs["Base Color"])
        if attrs.get("alphaBlending") == "true":
            nt.links.new(n.outputs["Alpha"], bsdf.inputs["Alpha"])
    nimg = _image(tex.get("Normalmap", {}).get("path"), non_color=True)
    if nimg:
        n = nt.nodes.new("ShaderNodeTexImage")
        n.image = nimg
        n.location = (-700, -200)
        nm = nt.nodes.new("ShaderNodeNormalMap")
        nm.location = (-300, -200)
        nt.links.new(n.outputs["Color"], nm.inputs["Color"])
        nt.links.new(nm.outputs["Normal"], bsdf.inputs["Normal"])


def remember_normals(me, want):
    """Manche GIANTS-Normalen kann Blender nicht genau darstellen (entartete Dreiecke, Normale gegen die Fläche). Dann
    merkt sich bge_nrm, was Blender daraus macht: unverändert zurückgelesen gilt die Normale als Original."""
    got = np.empty(len(want) * 3, np.float32)
    me.corner_normals.foreach_get("vector", got)
    got = got.reshape(-1, 3)
    length = np.linalg.norm(want, axis=1)
    cos = np.einsum("ij,ij->i", got, want) / np.maximum(length, 1e-12)
    if np.any(cos < 0.99995):
        a = me.attributes.new("bge_nrm", "FLOAT_VECTOR", "CORNER")
        a.data.foreach_set("vector", got.ravel())


def make_mesh(pkg_dir, mo):
    a = pio.read_arrays(pkg_dir, mo)
    verts, cv, vid, ts = a["verts"], a["corner_vert"], a["corner_vid"], a["tri_subset"]
    me = bpy.data.meshes.new(short(mo["name"]))
    V, C = len(verts), len(cv)
    T = C // 3
    me.vertices.add(V)
    me.vertices.foreach_set("co", verts.ravel())
    me.loops.add(C)
    me.loops.foreach_set("vertex_index", cv)
    me.polygons.add(T)
    me.polygons.foreach_set("loop_start", np.arange(0, C, 3, dtype=np.int32))
    me.update(calc_edges=True)
    me.polygons.foreach_set("material_index", ts)
    at = me.attributes.new("bge_vid", "INT", "CORNER")
    at.data.foreach_set("value", vid)
    for k in range(4):
        uv = a.get("corner_uv%d" % k)
        if uv is not None:
            layer = me.uv_layers.new(name="UV%d" % k)
            layer.data.foreach_set("uv", uv.ravel())
    col = a.get("corner_color")
    if col is not None:
        ca = me.color_attributes.new("Color", "FLOAT_COLOR", "CORNER")
        ca.data.foreach_set("color", col.ravel())
    gen = a.get("corner_generic")
    if gen is not None:
        ga = me.attributes.new("bge_generic", "FLOAT", "CORNER")
        ga.data.foreach_set("value", gen)
    nrm = a.get("corner_normal")
    if nrm is not None and C:
        me.normals_split_custom_set(nrm)
    me.update()
    if nrm is not None and C:
        remember_normals(me, nrm)
    me["bge_uid"] = mo["uid"]
    me["bge_name"] = mo["name"]
    me["bge_bl_name"] = me.name
    me["bge_shape_id"] = mo["shape_id"]
    return me, a.get("vert_bones"), a.get("vert_weights")


def add_vertex_groups(ob, mo, vb, vw):
    names = []
    for i, b in enumerate(mo["bones"]):
        nm = short(b["name"] or "bone%d" % i)
        if nm in names:
            nm = short("%s.%d" % (b["name"], i))
        names.append(nm)
        ob.vertex_groups.new(name=nm)
    ob["bge_bones"] = json.dumps({names[i]: mo["bones"][i]["node"] for i in range(len(names))})
    if vb is None or vw is None:
        return names
    for k in range(vb.shape[1]):
        b, w = vb[:, k], vw[:, k]
        m = (b >= 0) & (w > 0)
        for bi in np.unique(b[m]):
            sel = m & (b == bi)
            idx = np.nonzero(sel)[0]
            ws = w[sel]
            g = ob.vertex_groups[int(bi)]
            for wv in np.unique(ws):
                g.add(idx[ws == wv].tolist(), float(wv), "REPLACE")
    return names


def _window_override():
    wm = bpy.context.window_manager
    if wm and wm.windows:
        return {"window": wm.windows[0]}
    return {}


def add_armature(ob, mo, names, objs, coll):
    """Armature-Vorschau: Bones in Bind-Pose, jeder folgt per Copy Transforms seinem Empty."""
    arm = bpy.data.armatures.new(short(ob.name + "_bones"))
    ao = bpy.data.objects.new(short(ob.name + "_bones"), arm)
    coll.objects.link(ao)
    ao.parent = ob
    ao["bge_role"] = "armature"
    ao.show_in_front = True
    arm.display_type = "STICK"
    view_layer = bpy.context.view_layer
    prev = view_layer.objects.active
    view_layer.objects.active = ao
    with bpy.context.temp_override(**_window_override()):
        bpy.ops.object.mode_set(mode="EDIT")
        for i, b in enumerate(mo["bones"]):
            eb = arm.edit_bones.new(names[i])
            eb.head = (0.0, 0.0, 0.0)
            eb.tail = (0.0, 0.05, 0.0)
            loc, rot, _sca = cols_to_matrix(b["matrix"]).decompose()
            eb.matrix = Matrix.LocRotScale(loc, rot, None)
        bpy.ops.object.mode_set(mode="OBJECT")
    view_layer.objects.active = prev
    for i, b in enumerate(mo["bones"]):
        tgt = objs.get(b["node"])
        if tgt is None or tgt is ob:
            continue
        sca = cols_to_matrix(b["matrix"]).to_scale()
        if any(abs(s - 1.0) > 1e-4 for s in sca):
            continue
        c = ao.pose.bones[names[i]].constraints.new("COPY_TRANSFORMS")
        c.target = tgt
    mod = ob.modifiers.new("Better GE Bones", "ARMATURE")
    mod.object = ao
    mod.use_vertex_groups = True
    try:
        ao.hide_set(True)  # verformt weiter, stört aber nicht im Viewport
    except Exception:
        pass
    return ao


def clear_default_scene():
    """Leert die Startszene (nur wenn noch keine Datei geöffnet ist)."""
    if bpy.data.filepath:
        return
    for ob in list(bpy.data.objects):
        bpy.data.objects.remove(ob)
    for coll in (bpy.data.meshes, bpy.data.materials, bpy.data.cameras, bpy.data.lights, bpy.data.curves):
        for x in list(coll):
            if x.users == 0:
                coll.remove(x)
    for c in list(bpy.data.collections):
        if not c.objects and not c.children and not c.get("bge_collection"):
            bpy.data.collections.remove(c)


def open_package(pkg_dir, frame=True):
    man = pio.read_manifest(pkg_dir)
    scene = bpy.context.scene
    clear_default_scene()
    scene["bge_package"] = pkg_dir
    scene["bge_session"] = man["session"]
    coll = bpy.data.collections.new(short("Better GE - " + man["map_name"]))
    scene.collection.children.link(coll)
    coll["bge_collection"] = True
    root = bpy.data.objects.new(ROOT_NAME, None)
    root.rotation_euler = (math.pi / 2, 0.0, 0.0)
    root.empty_display_size = 0.5
    root["bge_uid"] = "root"
    root.lock_rotation = (True, True, True)
    coll.objects.link(root)

    materials = {m["uid"]: m for m in man["materials"]}
    mats = {}

    def get_mat(uid):
        if uid not in mats:
            mo = materials.get(uid)
            mats[uid] = make_material(mo) if mo else None
        return mats[uid]

    meshes = {}
    for mo in man["meshes"]:
        meshes[mo["uid"]] = (mo,) + make_mesh(pkg_dir, mo)

    splines = {c["uid"]: c for c in man["curves"]}
    curve_data = {}

    objs = {}
    for n in man["nodes"]:
        mesh = data = meshes[n["mesh"]][1] if n.get("mesh") in meshes else None
        name = short(n["name"] + (" (Proxy)" if n["proxy"] else ""))
        values = {a["name"]: a["value"] for a in n["attrs"]}
        if not n["proxy"]:
            if n.get("curve") in splines:
                if n["curve"] not in curve_data:
                    curve_data[n["curve"]] = curves.make_curve(short(splines[n["curve"]]["name"]), splines[n["curve"]])
                data = curve_data[n["curve"]]
            elif n["tag"] == "Light":
                data = native.make_light(name, values)
            elif n["tag"] == "Camera":
                data = native.make_camera(name, values)
        ob = bpy.data.objects.new(name, data)
        coll.objects.link(ob)
        ob.parent = objs.get(n["parent"], root) if n["parent"] else root
        ob.rotation_mode = "XYZ"
        ob.location = n["translation"]
        ob.rotation_euler = [math.radians(x) for x in n["rotation"]]
        ob.scale = n["scale"]
        ob["bge_uid"] = n["uid"]
        ob["bge_tag"] = n["tag"]
        ob["bge_name"] = n["name"]
        ob["bge_bl_name"] = ob.name
        if n["proxy"]:
            ob["bge_proxy"] = True
            ob.empty_display_type = "PLAIN_AXES"
            ob.empty_display_size = 0.1
            ob.lock_location = (True, True, True)
            ob.lock_rotation = (True, True, True)
            ob.lock_scale = (True, True, True)
        else:
            names = native.native_names(n["tag"])
            set_attr_props(ob, n["attrs"], names)
            set_user_props(ob, n["user_attrs"])
            if names:
                native.remember(ob, values)
            if n.get("curve") in splines and splines[n["curve"]]["kind"] == "cubic":
                curves.add_preview(ob)
            if data is None:
                ob.empty_display_type = {"AudioSource": "SPHERE", "ReferenceNode": "CUBE"}.get(n["tag"], "PLAIN_AXES")
                ob.empty_display_size = 0.1
        if mesh is not None:
            mo = meshes[n["mesh"]][0]
            want = [get_mat(u) for u in n["materials"]] or [None]
            want = (want + [want[-1]] * mo["num_subsets"])[: max(mo["num_subsets"], 1)]
            if len(mesh.materials) == 0:
                for m in want:
                    mesh.materials.append(m)
            elif [s.material for s in ob.material_slots] != want:
                for i, m in enumerate(want):
                    if i < len(ob.material_slots):
                        ob.material_slots[i].link = "OBJECT"
                        ob.material_slots[i].material = m
        objs[n["uid"]] = ob

    # Skins: Vertex-Gruppen und Armature-Vorschau
    done = set()
    for n in man["nodes"]:
        if n.get("mesh") not in meshes or n["proxy"]:
            continue
        mo, me, vb, vw = meshes[n["mesh"]]
        if mo["skin"] == "none":
            continue
        ob = objs[n["uid"]]
        names = add_vertex_groups(ob, mo, vb if mo["uid"] not in done else None, vw)
        done.add(mo["uid"])
        try:
            add_armature(ob, mo, names, objs, coll)
        except Exception as e:
            print("Better GE: Armature für %s nicht angelegt: %s" % (ob.name, e))

    lc = bpy.context.view_layer.layer_collection.children.get(coll.name)
    if lc is not None:
        bpy.context.view_layer.active_layer_collection = lc
    scene["bge_root"] = root.name
    if frame and not bpy.app.background:
        frame_all()
    return root


def frame_all():
    try:
        for win in bpy.context.window_manager.windows:
            for area in win.screen.areas:
                if area.type == "VIEW_3D":
                    region = next(r for r in area.regions if r.type == "WINDOW")
                    with bpy.context.temp_override(window=win, area=area, region=region):
                        bpy.ops.view3d.view_all()
                    area.spaces.active.clip_end = max(area.spaces.active.clip_end, 10000.0)
    except Exception as e:
        print("Better GE: Ansicht nicht angepasst: %s" % e)
