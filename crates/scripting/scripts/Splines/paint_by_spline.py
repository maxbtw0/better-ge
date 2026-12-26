# Name: Paint by Spline
# Description: Paints ground textures, foliage or info layers along the selected splines or clears them there
#
# One tool for everything that can be painted along a spline. “Action” decides which fields apply.

import betterGE as ge
import betterGE_tools as tools

NONE = "None"
TEXTURE, FOLIAGE, FOLIAGE_TYPE, FOLIAGE_ALL, INFO, INFO_CLEAR = range(6)
ACTIONS = ["Paint ground texture", "Paint foliage", "Clear foliage type", "Clear all foliage", "Paint info layer", "Clear info layer"]
SIDES = ["both", "left", "right"]


class Texture:
    """Ground texture with an admixture."""

    def __init__(self, box, textures, changed):
        self.textures = textures
        self.texture = box.choice("Texture", textures or [NONE])
        row = box.row()
        self.extra = row.choice("Admixture", [NONE] + textures, 0, onChange=changed)
        self.share = row.number("Share (%)", 30, min=0, max=100, decimals=0)

    def enable(self, on):
        self.texture.setEnabled(on)
        self.extra.setEnabled(on)
        self.share.setEnabled(on and self.extra.getValue() > 0)

    def paint(self, **options):
        name = self.textures[self.texture.getValue()]
        extra = self.extra.getValue()
        share = self.share.getValue() / 100 if extra else 0.0
        n = ge.paintGroundTextureArea(name, share=(share, 1.0), **options)
        if share > 0:
            n += ge.paintGroundTextureArea(self.textures[extra - 1], share=(0.0, share), **options)
        return n


def main():
    textures, types = tools.ground_textures(), tools.foliage_types()
    win = ge.Window("Paint by Spline", width=480, height=780)
    refresh = lambda _=None: enable()
    action = win.group("Action").choice("Action", ACTIONS, TEXTURE, onChange=refresh,
                                        tooltip="Clearing an info layer sets the chosen channels to 0")

    g = win.group("Strip")
    row = g.row()
    width = row.number("Width (m)", 4, min=0.1, max=1000, tooltip="Total width")
    gap = row.number("Leave out the middle (m)", 0, min=0, max=999, tooltip="Width that stays free in the middle, e.g. for a road")
    row = g.row()
    side = row.choice("Side", ["Both", "Left", "Right"], 0, tooltip="Along the direction of the spline")
    keep_fields = row.checkbox("Leave out fields", True, tooltip="Do not paint or clear foliage and info layers on field ground")

    texture = Texture(win.group("Ground texture"), textures, refresh)
    g = win.group("Edges of the ground texture")
    row = g.row()
    edges = row.checkbox("Paint edges", False, onChange=refresh, tooltip="Second texture that continues outside the strip")
    edge_width = row.number("Width per side (m)", 2, min=0.1, max=500)
    edge = Texture(g, textures, refresh)

    g = win.group("Foliage and info layer")
    row = g.row()
    kind = row.choice("Foliage", types or ["–"])
    state = row.number("State", 1, min=1, max=1023, decimals=0, tooltip="Growth state as in the terrain brush")
    picker = tools.LayerPicker(g)

    g = win.group("Random")
    share = g.number("Density (%)", 100, min=0, max=100, decimals=0, tooltip="Share of the painted area for foliage and info layers")
    row = g.row()
    patch = row.number("Patch size (m)", 1, min=0, max=100, tooltip="Size of the random patches, 0 = single pixels")
    fray = row.number("Fraying (± m)", 0, min=0, max=50, tooltip="Makes the edges of the strip irregular")
    seed = tools.seed_row(g)
    info = win.label("Works on the selected splines")

    def enable():
        a = action.getValue()
        ground = a == TEXTURE and bool(textures)
        texture.enable(ground)
        edges.setEnabled(ground)
        edge_width.setEnabled(ground and edges.getValue())
        edge.enable(ground and edges.getValue())
        kind.setEnabled(a in (FOLIAGE, FOLIAGE_TYPE) and bool(types))
        state.setEnabled(a == FOLIAGE and bool(types))
        picker.setEnabled(a in (INFO, INFO_CLEAR))
        if a == INFO_CLEAR:
            picker.named.setEnabled(False)
            picker.value_box.setEnabled(False)
        keep_fields.setEnabled(a != TEXTURE)
        share.setEnabled(a != TEXTURE)

    def paint(splines):
        a = action.getValue()
        half, inner = width.getValue() / 2, gap.getValue() / 2
        if inner >= half:
            return "The gap is as wide as the strip"
        options = dict(splines=splines, inner=inner, outer=half, side=SIDES[side.getValue()],
                       patch=patch.getValue(), fray=fray.getValue(), seed=int(seed.getValue()))
        if a == TEXTURE:
            if not textures:
                return "The map has no ground textures"
            if any(t[2] is None for t in ge.getGroundTextures()):
                return "The ground textures are still loading, please try again in a moment"
            n = texture.paint(**options)
            if edges.getValue():
                n += edge.paint(**{**options, "inner": half, "outer": half + edge_width.getValue()})
            return f"{ACTIONS[a]} on {len(splines)} spline(s): {n} texel(s) changed"
        if a in (FOLIAGE, FOLIAGE_TYPE) and not types or a >= INFO and not picker.planes:
            return "The map has no such layer"
        options["share"] = (0.0, share.getValue() / 100)
        if keep_fields.getValue():
            options["onPlane"] = tools.not_on_fields()
        if a in (FOLIAGE, FOLIAGE_TYPE):
            name = types[kind.getValue()]
            n = ge.paintFoliageArea(name, int(state.getValue()) if a == FOLIAGE else 1, remove=a == FOLIAGE_TYPE, **options)
        elif a == FOLIAGE_ALL:
            n = sum(ge.paintDataPlaneArea(p["id"], 0, **options) for p in ge.getDataPlanes() if p["kind"] == "foliage")
        else:
            plane, group = picker.key()
            n = ge.paintDataPlaneArea(plane, picker.value() if a == INFO else 0, group, **options)
        return f"{ACTIONS[a]} on {len(splines)} spline(s): {n} pixel(s) changed"

    def run():
        splines = tools.usable_splines()
        text = paint(splines) if splines else "No suitable spline selected"
        if splines:
            print(text)
        info.setValue(text)

    bar = win.footer()
    bar.button("Close", win.close)
    bar.button("Run", run, primary=True)
    enable()


main()
