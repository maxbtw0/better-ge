# Name: Place Objects on Terrain
# Description: Puts all selected objects at the terrain height (only the Y position changes)
#
# Rebuild of GIANTS Editor scripts/map/terrain/placeObjectsOnTerrain.lua. Difference: the height offset is calculated
# in the space of the parent (GE: in the space of the object itself, inaccurate for rotated objects). With an untilted
# parent only the Y component of the translation changes, as in the GE.

import betterGE as ge


def main():
    selection = ge.getSelected()
    if not selection:
        print("Select objects to place")
        return
    if not ge.hasTerrain():
        print("No terrain loaded")
        return

    placed = unchanged = outside = 0
    # Parents before children, so that a child ends up on the terrain after its parent was moved.
    for node in ge.sortByHierarchy(selection):
        if ge.getType(node) == "TerrainTransformGroup":
            continue
        x, y, z = ge.getWorldTranslation(node)
        height = ge.getTerrainHeight(x, z)
        if height is None:
            outside += 1
            continue
        dy = height - y
        if abs(dy) < 1e-5:
            unchanged += 1
            continue
        dx, dy_local, dz = ge.worldDirectionToLocal(ge.getParent(node), 0.0, dy, 0.0)
        # Do not write rounding noise into x/z.
        eps = abs(dy) * 1e-6
        dx = 0.0 if abs(dx) <= eps else dx
        dz = 0.0 if abs(dz) <= eps else dz
        tx, ty, tz = ge.getTranslation(node)
        ge.setTranslation(node, tx + dx, ty + dy_local, tz + dz)
        placed += 1

    msg = f"{placed} object(s) placed"
    if unchanged:
        msg += f", {unchanged} already on the terrain"
    if outside:
        msg += f", {outside} outside the terrain"
    print(msg)


main()
