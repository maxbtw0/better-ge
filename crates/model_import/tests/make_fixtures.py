"""Schreibt die Testmodelle nach `tests/data/` (gleiche Szene als GLB, glTF, FBX und OBJ).

    blender --background --factory-startup --python crates/model_import/tests/make_fixtures.py

Szene in Blender-Koordinaten (Z oben): `body` ist ein Quader 2 x 4 x 6 m bei (10, 20, 3), `child` ein kleiner Würfel
an seiner Spitze, `twin` teilt sich das Mesh mit `child` und ist gespiegelt. `body` hat zwei Materialien.
"""

import os
from unittest.mock import patch

import bpy
from io_scene_fbx import export_fbx_bin

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "data")
bpy.ops.wm.read_factory_settings(use_empty=True)


def image(name, pixel, non_color=False):
    img = bpy.data.images.new(name, 8, 8, alpha=False)
    if non_color:
        img.colorspace_settings.name = "Non-Color"
    img.pixels = [c for y in range(8) for x in range(8) for c in (*pixel(x, y), 1.0)]
    img.filepath_raw = os.path.join(OUT, name + ".png")
    img.file_format = "PNG"
    img.save()
    return img


def material(name, color, rough, metal):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1.0)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    return m, b


os.makedirs(OUT, exist_ok=True)
paint, bsdf = material("paint", (1, 1, 1), 0.5, 0.0)
tree = paint.node_tree
# Untere Bildhälfte rot, obere blau: zeigt, ob V richtig herum ankommt.
tex = tree.nodes.new("ShaderNodeTexImage")
tex.image = image("paint_color", lambda x, y: (1, 0, 0) if y < 4 else (0, 0, 1))
tree.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
nrm = tree.nodes.new("ShaderNodeTexImage")
nrm.image = image("paint_nrm", lambda x, y: (0.5, 0.75, 0.93), True)
nmap = tree.nodes.new("ShaderNodeNormalMap")
tree.links.new(nrm.outputs["Color"], nmap.inputs["Color"])
tree.links.new(nmap.outputs["Normal"], bsdf.inputs["Normal"])
steel, _ = material("steel", (0.2, 0.4, 0.6), 0.25, 1.0)


def cube(name, size):
    bpy.ops.mesh.primitive_cube_add(size=1)
    o = bpy.context.object
    o.name = o.data.name = name
    for v in o.data.vertices:
        v.co = [c * s for c, s in zip(v.co, size)]
    return o


body = cube("body", (2, 4, 6))
body.location = (10, 20, 3)
body.data.materials.append(paint)
body.data.materials.append(steel)
body.data.polygons[0].material_index = 1
body["capacity"] = 1200
child = cube("child", (0.5, 0.5, 0.5))
child.parent = body
child.location = (0, 0, 3.25)
child.rotation_euler = (0, 0, 0.5)
child.data.materials.append(steel)
twin = bpy.data.objects.new("twin", child.data)
bpy.context.collection.objects.link(twin)
twin.location = (0, 0, 0.25)
twin.scale = (-1, 1, 1)
bpy.context.view_layer.update()

p = lambda n: os.path.join(OUT, n)
bpy.ops.export_scene.gltf(filepath=p("scene.glb"), export_format="GLB", export_extras=True)
bpy.ops.export_scene.gltf(filepath=p("scene.gltf"), export_format="GLTF_SEPARATE", export_extras=True)

# Blender writes both filename fields even when the export uses relative paths.
original_video_path = export_fbx_bin._gen_vid_path


def relative_video_paths(image, scene_data):
    _, relative = original_video_path(image, scene_data)
    return relative, relative


with patch.object(export_fbx_bin, "_gen_vid_path", relative_video_paths):
    bpy.ops.export_scene.fbx(filepath=p("scene.fbx"), use_custom_props=True, path_mode="STRIP")
    bpy.ops.export_scene.fbx(filepath=p("embedded.fbx"), path_mode="COPY", embed_textures=True)
bpy.ops.wm.obj_export(filepath=p("scene.obj"), path_mode="STRIP")
