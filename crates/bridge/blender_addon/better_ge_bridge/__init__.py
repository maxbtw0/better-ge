"""Better GE Bridge: Modelle aus Better GE in Blender bearbeiten und verlustfrei zurückschicken."""

bl_info = {
    "name": "Better GE Bridge",
    "author": "Better GE",
    "version": (2, 0, 0),
    "blender": (4, 2, 0),
    "location": "3D-Ansicht > Seitenleiste > Better GE",
    "description": "Austausch mit Better GE (Meshes, Lichter, Kameras, Splines, GIANTS-Attribute, Materialien, Skin)",
    "category": "Import-Export",
}

import bpy

from . import build, collect, curves, native, package_io, ui


def register():
    bpy.types.Scene.bge_merge_materials = bpy.props.BoolProperty(
        name="Identische Materialien zusammenfassen",
        description="Neue Materialien, die einem vorhandenen gleichen (Name egal), werden in Better GE mit diesem "
        "zusammengefasst. Aus: jedes Blender-Material bleibt ein eigenes GIANTS-Material",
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
