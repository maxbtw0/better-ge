# Name: Place Objects on Terrain
# Description: Setzt alle ausgewählten Objekte auf die Terrainhöhe (nur die Y-Position ändert sich)
#
# Nachbau von GIANTS Editor scripts/map/terrain/placeObjectsOnTerrain.lua. Abweichung: Der Höhenversatz wird im
# Raum des Elternteils gerechnet (GE: im Raum des Objekts selbst, ungenau bei gedrehten Objekten). Bei ungekipptem
# Elternteil ändert sich wie in GE nur die Y-Komponente der Translation.

import bettereditor as be


def main():
    selection = be.get_selection()
    if not selection:
        print("Objekte zum Platzieren auswählen")
        return
    if not be.has_terrain():
        print("Kein Terrain geladen")
        return

    placed = unchanged = outside = 0
    # Eltern vor Kindern, damit ein Kind nach dem Verschieben seines Elternteils auf dem Terrain landet.
    for node in be.sort_by_hierarchy(selection):
        if be.get_type(node) == "TerrainTransformGroup":
            continue
        x, y, z = be.get_world_translation(node)
        height = be.get_terrain_height(x, z)
        if height is None:
            outside += 1
            continue
        dy = height - y
        if abs(dy) < 1e-5:
            unchanged += 1
            continue
        dx, dy_local, dz = be.world_direction_to_local(be.get_parent(node), 0.0, dy, 0.0)
        # Rundungsrauschen nicht in x/z schreiben.
        eps = abs(dy) * 1e-6
        dx = 0.0 if abs(dx) <= eps else dx
        dz = 0.0 if abs(dz) <= eps else dz
        tx, ty, tz = be.get_translation(node)
        be.set_translation(node, tx + dx, ty + dy_local, tz + dz)
        placed += 1

    msg = f"{placed} Objekt(e) platziert"
    if unchanged:
        msg += f", {unchanged} lagen bereits auf dem Terrain"
    if outside:
        msg += f", {outside} außerhalb des Terrains"
    print(msg)


main()
