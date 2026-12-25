"""Panels (3D-Ansicht → Seitenleiste → Better GE) und Operatoren."""

import json
import os
import shutil

import bpy
from bpy.props import EnumProperty, StringProperty

from . import build, collect, curves, native
from . import package_io as pio

STD_SLOTS = ["Texture", "Normalmap", "Glossmap", "Emissivemap"]
TABS = [("Transform", "Transform"), ("Form", "Form"), ("Licht", "Licht"), ("Sichtbarkeit", "Sichtbarkeit Bedingungen")]
_enum_cache = {}


def manifest(context):
    pkg = context.scene.get("bge_package")
    if not pkg or not os.path.isfile(os.path.join(pkg, "manifest.json")):
        return None
    try:
        return pio.read_manifest(pkg)
    except Exception:
        return None


def active_material(context):
    """Material des aktiven Slots (`context.material` gibt es nur im Properties-Editor)."""
    ob = context.object
    return ob.active_material if ob is not None else None


def node_tag(ob):
    return collect.object_tag(ob)


def applies(field, tag):
    a = field["applies"]
    return a == "Any" or (a == "Shape" and tag == "Shape") or (a == "Group" and tag in ("Shape", "TransformGroup")) or (a == "Light" and tag == "Light") or (a == "HeightManipulator" and tag == "PPHeightManipulator")


def shader_def(man, filename):
    if not man or not filename:
        return None
    f = filename.replace("\\", "/").lower()
    for s in man["shaders"]:
        if s["filename"].replace("\\", "/").lower() == f or os.path.basename(s["filename"]).lower() == os.path.basename(f):
            return s
    return None


def active_groups(sd, variation):
    if sd and variation:
        for v in sd["variations"]:
            if v["name"] == variation:
                return set(v["groups"]) | {"base"}
    return {"base"}


def default_value(field):
    k, d = field["kind"], field["default"]
    if k == "bool":
        return bool(d)
    if k == "int":
        return int(d or 0)
    if k == "float":
        return float(d or 0.0)
    if k == "color":
        return [float(x) for x in (d or [1, 1, 1])]
    if k == "choice":
        return d or (field["options"][0] if field["options"] else "")
    return ""


# ------------------------------------------------------------------ Operatoren


class BGE_OT_send(bpy.types.Operator):
    bl_idname = "bge.send"
    bl_label = "An Better GE senden"
    bl_description = "Schickt den aktuellen Stand an Better GE; dort erscheint eine Änderungsliste zum Übernehmen"

    @classmethod
    def poll(cls, context):
        return bool(context.scene.get("bge_package"))

    def execute(self, context):
        try:
            seq, _d, n_obj, n_mesh = collect.send(context)
        except Exception as e:
            self.report({"ERROR"}, "Senden fehlgeschlagen: %s" % e)
            return {"CANCELLED"}
        self.report({"INFO"}, "An Better GE gesendet (#%d: %d Objekte, %d Meshes)" % (seq, n_obj, n_mesh))
        return {"FINISHED"}


def _library_items(self, context):
    man = manifest(context)
    items = [(m["uid"], "%s  (Id %d)" % (m["name"], m["material_id"]), m.get("shader") or "") for m in (man["materials"] if man else [])]
    _enum_cache["library"] = items or [("", "keine", "")]
    return _enum_cache["library"]


class BGE_OT_pick_material(bpy.types.Operator):
    bl_idname = "bge.pick_material"
    bl_label = "Material aus Better GE"
    bl_description = "Material der Map zuweisen (Bearbeitungsmodus: ausgewählten Faces, sonst dem aktiven Slot)"
    bl_property = "material"
    material: EnumProperty(name="Material", items=_library_items)

    @classmethod
    def poll(cls, context):
        return context.object is not None and context.object.type == "MESH" and manifest(context) is not None

    def invoke(self, context, event):
        context.window_manager.invoke_search_popup(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        man = manifest(context)
        mo = next((m for m in man["materials"] if m["uid"] == self.material), None)
        if mo is None:
            return {"CANCELLED"}
        mat = build.find_material(mo["uid"]) or build.make_material(mo)
        ob = context.object
        if context.mode == "EDIT_MESH":
            idx = next((i for i, s in enumerate(ob.material_slots) if s.material == mat), None)
            if idx is None:
                ob.data.materials.append(mat)
                idx = len(ob.material_slots) - 1
            ob.active_material_index = idx
            bpy.ops.object.material_slot_assign()
        else:
            if not ob.material_slots:
                ob.data.materials.append(mat)
            else:
                ob.material_slots[ob.active_material_index].material = mat
        return {"FINISHED"}


def _shader_items(self, context):
    man = manifest(context)
    items = [("", "(kein Shader)", "")] + [(s["filename"], os.path.basename(s["filename"]), s["filename"]) for s in (man["shaders"] if man else [])]
    _enum_cache["shaders"] = items
    return items


class BGE_OT_set_shader(bpy.types.Operator):
    bl_idname = "bge.set_shader"
    bl_label = "Shader wählen"
    bl_property = "shader"
    shader: EnumProperty(name="Shader", items=_shader_items)

    @classmethod
    def poll(cls, context):
        return active_material(context) is not None

    def invoke(self, context, event):
        context.window_manager.invoke_search_popup(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        mat = active_material(context)
        mat["ge_shader"] = self.shader
        if "ge_variation" not in mat:
            mat["ge_variation"] = ""
        return {"FINISHED"}


def _variation_items(self, context):
    man = manifest(context)
    mat = active_material(context)
    sd = shader_def(man, mat.get("ge_shader") if mat else None)
    items = [("", "(keine Variation)", "")] + [(v["name"], v["name"], " ".join(v["groups"])) for v in (sd["variations"] if sd else [])]
    _enum_cache["variations"] = items
    return items


class BGE_OT_set_variation(bpy.types.Operator):
    bl_idname = "bge.set_variation"
    bl_label = "Variation wählen"
    bl_property = "variation"
    variation: EnumProperty(name="Variation", items=_variation_items)

    @classmethod
    def poll(cls, context):
        return active_material(context) is not None

    def invoke(self, context, event):
        context.window_manager.invoke_search_popup(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        active_material(context)["ge_variation"] = self.variation
        return {"FINISHED"}


class BGE_OT_make_giants(bpy.types.Operator):
    bl_idname = "bge.make_giants_material"
    bl_label = "Als GIANTS-Material einrichten"
    bl_description = "Gibt dem Material GIANTS-Daten (vehicleShader, Farbe aus dem Viewport)"

    @classmethod
    def poll(cls, context):
        return active_material(context) is not None

    def execute(self, context):
        mat = active_material(context)
        mat["ge_shader"] = "$data/shaders/vehicleShader.xml"
        mat["ge_variation"] = ""
        mat["ge_p_colorScale"] = list(mat.diffuse_color)[:3]
        if "ge_slot" not in mat:
            mat["ge_slot"] = ""
        return {"FINISHED"}


class BGE_OT_add_slot_name(bpy.types.Operator):
    bl_idname = "bge.add_slot_name"
    bl_label = "Slot-Name setzen"
    bl_description = "Material-Slot-Name anlegen (Fahrzeug-XML: <material materialSlotName=\"…\">)"

    @classmethod
    def poll(cls, context):
        return active_material(context) is not None

    def execute(self, context):
        mat = active_material(context)
        if "ge_slot" not in mat:
            mat["ge_slot"] = ""
        return {"FINISHED"}


class BGE_OT_add_param(bpy.types.Operator):
    bl_idname = "bge.add_param"
    bl_label = "Parameter setzen"
    name: StringProperty()

    def execute(self, context):
        mat = active_material(context)
        sd = shader_def(manifest(context), mat.get("ge_shader"))
        p = next((p for p in (sd["params"] if sd else []) if p["name"] == self.name), None)
        mat["ge_p_" + self.name] = [float(x) for x in (p["default"] if p else [0.0])] or [0.0]
        return {"FINISHED"}


class BGE_OT_remove_prop(bpy.types.Operator):
    bl_idname = "bge.remove_prop"
    bl_label = "Entfernen"
    bl_description = "Wert entfernen (Shader-Standard bzw. Slot leer)"
    key: StringProperty()
    target: StringProperty(default="MATERIAL")

    def execute(self, context):
        idb = active_material(context) if self.target == "MATERIAL" else context.object
        if idb is not None and self.key in idb:
            if self.key.startswith(("ge_t_", "ge_m_")):
                idb[self.key] = ""
            else:
                del idb[self.key]
        return {"FINISHED"}


class BGE_OT_add_texture(bpy.types.Operator):
    bl_idname = "bge.add_texture"
    bl_label = "Textur setzen"
    key: StringProperty()
    filepath: StringProperty(subtype="FILE_PATH")
    filter_glob: StringProperty(default="*.dds;*.png", options={"HIDDEN"})

    def invoke(self, context, event):
        man = manifest(context)
        if man and not self.filepath:
            self.filepath = man["data_dir"] + "/"
        context.window_manager.fileselect_add(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        active_material(context)[self.key] = bpy.path.abspath(self.filepath).replace("\\", "/")
        return {"FINISHED"}


def _missing_attr_items(self, context):
    man = manifest(context)
    ob = context.object
    items = []
    if man and ob:
        tag = node_tag(ob)
        for f in man["schema"]:
            if applies(f, tag) and ("ge_" + f["name"]) not in ob and f["name"] not in native.native_names(tag):
                items.append((f["name"], "%s (%s)" % (f["label"], f["name"]), f["tab"]))
    _enum_cache["attrs"] = items or [("", "alle vorhanden", "")]
    return _enum_cache["attrs"]


class BGE_OT_add_attr(bpy.types.Operator):
    bl_idname = "bge.add_attr"
    bl_label = "Attribut hinzufügen"
    bl_property = "attr"
    attr: EnumProperty(name="Attribut", items=_missing_attr_items)

    def invoke(self, context, event):
        context.window_manager.invoke_search_popup(self)
        return {"RUNNING_MODAL"}

    def execute(self, context):
        man = manifest(context)
        f = next((f for f in man["schema"] if f["name"] == self.attr), None)
        if f:
            context.object["ge_" + f["name"]] = default_value(f)
        return {"FINISHED"}


class BGE_OT_spline_preview(bpy.types.Operator):
    bl_idname = "bge.spline_preview"
    bl_label = "Verlauf wie im GIANTS Editor"
    bl_description = "Zeigt die kubische Spline so, wie der GIANTS Editor sie aus den Punkten berechnet"

    @classmethod
    def poll(cls, context):
        return context.object is not None and context.object.type == "CURVE"

    def execute(self, context):
        curves.add_preview(context.object)
        return {"FINISHED"}


class BGE_OT_add_user_attr(bpy.types.Operator):
    bl_idname = "bge.add_user_attr"
    bl_label = "Benutzerattribut hinzufügen"
    name: StringProperty(name="Name")
    kind: EnumProperty(
        name="Typ",
        items=[(k, k, "") for k in ("boolean", "integer", "float", "string", "scriptCallback")],
        default="string",
    )

    def invoke(self, context, event):
        return context.window_manager.invoke_props_dialog(self)

    def execute(self, context):
        ob = context.object
        if not self.name.strip():
            return {"CANCELLED"}
        ob["geu_" + self.name] = {"boolean": False, "integer": 0, "float": 0.0}.get(self.kind, "")
        types = json.loads(ob.get("bge_user_types", "{}"))
        types[self.name] = self.kind
        ob["bge_user_types"] = json.dumps(types)
        return {"FINISHED"}


class BGE_OT_install(bpy.types.Operator):
    bl_idname = "bge.install_addon"
    bl_label = "Add-on dauerhaft installieren"
    bl_description = "Kopiert das Add-on in den Add-on-Ordner dieser Blender-Version und aktiviert es"

    def execute(self, context):
        src = os.path.dirname(os.path.abspath(__file__))
        dst_root = bpy.utils.user_resource("SCRIPTS", path="addons", create=True)
        dst = os.path.join(dst_root, "better_ge_bridge")
        if os.path.normcase(src) != os.path.normcase(dst):
            shutil.rmtree(dst, ignore_errors=True)
            shutil.copytree(src, dst, ignore=shutil.ignore_patterns("__pycache__"))
        try:
            bpy.ops.preferences.addon_enable(module="better_ge_bridge")
            bpy.ops.wm.save_userpref()
        except Exception as e:
            self.report({"WARNING"}, "Kopiert nach %s, Aktivieren fehlgeschlagen: %s" % (dst, e))
            return {"FINISHED"}
        self.report({"INFO"}, "Installiert: %s" % dst)
        return {"FINISHED"}


# ------------------------------------------------------------------ Panels


class BGE_PT_main(bpy.types.Panel):
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Better GE"
    bl_label = "Better GE"

    def draw(self, context):
        lay = self.layout
        man = manifest(context)
        if man is None:
            lay.label(text="Keine Better-GE-Sitzung", icon="INFO")
            lay.label(text="In Better GE: Datei → In Blender öffnen")
        else:
            lay.label(text=man["map_name"], icon="FILE_3D")
            lay.prop(context.scene, "bge_merge_materials")
            lay.operator("bge.send", icon="EXPORT")
        lay.operator("bge.install_addon", icon="PREFERENCES")


class BGE_PT_object(bpy.types.Panel):
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Better GE"
    bl_label = "Attribute"

    @classmethod
    def poll(cls, context):
        return context.object is not None and collect.data_kind(context.object) is not None

    def draw(self, context):
        lay = self.layout
        ob = context.object
        if ob.get("bge_proxy"):
            lay.label(text="Proxy: nur Bezugspunkt, wird nicht zurückgeschrieben", icon="LOCKED")
            return
        if ob.get("bge_role") == "armature" or ob.get("bge_uid") == "root":
            lay.label(text="Hilfsobjekt von Better GE", icon="INFO")
            return
        tag = node_tag(ob)
        lay.label(text="%s%s" % (tag, "" if ob.get("bge_uid", "").startswith("n") else "  (neu)"), icon="OBJECT_DATA")
        man = manifest(context)
        schema = man["schema"] if man else []
        known = set()
        if ob.type in {"LIGHT", "CAMERA"}:
            native.draw(lay, ob)
        elif ob.type == "CURVE" and tag == "Shape" and ob.data.splines:
            sp = ob.data.splines[0]
            lay.label(text="Spline: %s%s" % ({"NURBS": "kubisch", "POLY": "linear"}.get(sp.type, "Bézier (wird umgerechnet)"), ", geschlossen" if sp.use_cyclic_u else ""))
            if sp.type == "NURBS" and not curves.has_preview(ob):
                lay.operator("bge.spline_preview", icon="CURVE_DATA")
        for tab, label in TABS:
            fields = [f for f in schema if f["tab"] == tab and applies(f, tag) and ("ge_" + f["name"]) in ob]
            if not fields:
                continue
            box = lay.box()
            box.label(text=label)
            col = box.column(align=True)
            for f in fields:
                known.add("ge_" + f["name"])
                row = col.row(align=True)
                row.prop(ob, '["ge_%s"]' % f["name"], text=f["label"])
        other = sorted(k for k in ob.keys() if k.startswith("ge_") and k not in known)
        if other:
            box = lay.box()
            box.label(text="Weitere Attribute")
            col = box.column(align=True)
            for k in other:
                col.prop(ob, '["%s"]' % k, text=k[3:])
        user = sorted(k for k in ob.keys() if k.startswith("geu_"))
        if user:
            box = lay.box()
            box.label(text="Benutzerattribute")
            col = box.column(align=True)
            for k in user:
                col.prop(ob, '["%s"]' % bpy.utils.escape_identifier(k), text=k[4:])
        if man:
            lay.operator("bge.add_attr", icon="ADD")
            lay.operator("bge.add_user_attr", icon="ADD")


class BGE_PT_material(bpy.types.Panel):
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Better GE"
    bl_label = "Material"

    @classmethod
    def poll(cls, context):
        return context.object is not None and context.object.type == "MESH"

    def draw(self, context):
        lay = self.layout
        ob = context.object
        lay.template_list("MATERIAL_UL_matslots", "", ob, "material_slots", ob, "active_material_index", rows=3)
        lay.operator("bge.pick_material", icon="MATERIAL")
        mat = active_material(context)
        if mat is None:
            return
        row = lay.row(align=True)
        if "ge_slot" in mat:
            row.prop(mat, '["ge_slot"]', text="Slot-Name")
        else:
            row.label(text="Slot-Name: –")
            row.operator("bge.add_slot_name", text="", icon="ADD")
        if "ge_shader" not in mat:
            lay.label(text="Kein GIANTS-Material", icon="INFO")
            lay.operator("bge.make_giants_material")
            return
        man = manifest(context)
        sd = shader_def(man, mat.get("ge_shader"))
        col = lay.column(align=True)
        row = col.row(align=True)
        row.label(text="Shader: " + (os.path.basename(mat.get("ge_shader")) or "–"))
        row.operator("bge.set_shader", text="", icon="DOWNARROW_HLT")
        row = col.row(align=True)
        row.label(text="Variation: " + (mat.get("ge_variation") or "–"))
        row.operator("bge.set_variation", text="", icon="DOWNARROW_HLT")
        groups = active_groups(sd, mat.get("ge_variation"))
        box = lay.box()
        box.label(text="Parameter")
        shown = set()
        for p in (sd["params"] if sd else []):
            if p["group"] not in groups:
                continue
            key = "ge_p_" + p["name"]
            shown.add(key)
            row = box.row(align=True)
            if key in mat:
                row.prop(mat, '["%s"]' % key, text=p["name"])
                op = row.operator("bge.remove_prop", text="", icon="X")
                op.key, op.target = key, "MATERIAL"
            else:
                row.label(text="%s = %s" % (p["name"], " ".join("%g" % x for x in p["default"])))
                row.operator("bge.add_param", text="", icon="ADD").name = p["name"]
        for key in sorted(k for k in mat.keys() if k.startswith("ge_p_") and k not in shown):
            row = box.row(align=True)
            row.prop(mat, '["%s"]' % key, text=key[5:] + " (nicht im Shader)")
            op = row.operator("bge.remove_prop", text="", icon="X")
            op.key, op.target = key, "MATERIAL"
        box = lay.box()
        box.label(text="Texturen")
        slots = [("ge_t_" + s, s) for s in STD_SLOTS]
        slots += [("ge_m_" + t["name"], t["name"]) for t in (sd["textures"] if sd else []) if t["group"] in groups]
        extra = [(k, k[5:]) for k in mat.keys() if k.startswith(("ge_t_", "ge_m_")) and k not in dict(slots)]
        for key, label in slots + extra:
            row = box.row(align=True)
            if key in mat:
                row.prop(mat, '["%s"]' % key, text=label)
            else:
                row.label(text=label + ": Standard")
            op = row.operator("bge.add_texture", text="", icon="FILEBROWSER")
            op.key = key
            if key in mat and mat[key]:
                op2 = row.operator("bge.remove_prop", text="", icon="X")
                op2.key, op2.target = key, "MATERIAL"
        attrs = sorted(k for k in mat.keys() if k.startswith("ge_a_"))
        if attrs:
            box = lay.box()
            box.label(text="Material-Attribute")
            for k in attrs:
                box.prop(mat, '["%s"]' % k, text=k[5:])


CLASSES = (
    BGE_OT_send,
    BGE_OT_pick_material,
    BGE_OT_set_shader,
    BGE_OT_set_variation,
    BGE_OT_make_giants,
    BGE_OT_add_slot_name,
    BGE_OT_add_param,
    BGE_OT_remove_prop,
    BGE_OT_add_texture,
    BGE_OT_add_attr,
    BGE_OT_spline_preview,
    BGE_OT_add_user_attr,
    BGE_OT_install,
    BGE_PT_main,
    BGE_PT_object,
    BGE_PT_material,
)


def menu_send(self, context):
    if context.scene.get("bge_package"):
        self.layout.operator("bge.send", icon="EXPORT")
