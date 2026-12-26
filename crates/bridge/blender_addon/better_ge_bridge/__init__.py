"""Better GE Bridge: Modelle aus Better GE in Blender bearbeiten und verlustfrei zurückschicken."""

bl_info = {
    "name": "Better GE Bridge",
    "author": "Better GE",
    "version": (2, 0, 0),
    "blender": (3, 6, 0),
    "location": "3D View > Sidebar > Better GE",
    "description": "Exchange with Better GE (meshes, lights, cameras, splines, GIANTS attributes, materials, skin)",
    "category": "Import-Export",
}

import bpy

from . import build, collect, compat, curves, native, package_io, ui


def register():
    bpy.types.Scene.bge_merge_materials = bpy.props.BoolProperty(
        name="Merge identical materials",
        description="New materials that equal an existing one (regardless of the name) are merged with it "
        "in Better GE. Off: every Blender material stays its own GIANTS material",
        default=False,
    )
    for c in ui.CLASSES:
        bpy.utils.register_class(c)
    bpy.types.TOPBAR_MT_file.append(ui.menu_send)


def unregister():
    bpy.types.TOPBAR_MT_file.remove(ui.menu_send)
    for c in reversed(ui.CLASSES):
        bpy.utils.unregister_class(c)
    del bpy.types.Scene.bge_merge_materials
