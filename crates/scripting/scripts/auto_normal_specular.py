# Name: Auto Normal Specular
# Description: Weist Materialien die zur Diffuse-Textur passenden _normal- und _specular-Dateien zu
#
# Übernahme des GE-Skripts „Auto Normal Specular.lua“ (Max). Beispiele:
#   textures/wood06_diffuse.dds → wood06_normal.dds + wood06_specular.dds
#   textures/Backstein.dds      → Backstein_normal.dds + Backstein_specular.dds
# Specular heißt im Material „Glossmap“. Texturen aus dem Spiel ($data) bleiben unberührt. Groß- und Kleinschreibung
# wird von der Festplatte übernommen, weil das Spiel sie im Gegensatz zu Windows beachtet.

import os
import re

import betterGE as ge
import betterGE_tools as tools

EXTENSIONS = (".dds", ".png")
MAPS = [("Normalmap", "_normal"), ("Glossmap", "_specular")]


class Folders:
    """Dateinamen je Ordner in echter Schreibweise."""

    def __init__(self):
        self.known = {}

    def find(self, path):
        folder, name = os.path.split(path)
        if folder not in self.known:
            try:
                self.known[folder] = {f.lower(): f for f in os.listdir(folder)}
            except OSError:
                self.known[folder] = {}
        return self.known[folder].get(name.lower())

    def has_exactly(self, path):
        return self.find(path) == os.path.basename(path)


def companion(diffuse, suffix, folders):
    """Dateiname (wie in der i3d) der passenden Map oder `None`."""
    folder, name = re.match(r"(.*[/\\])?([^/\\]*)$", diffuse).groups()
    folder = folder or ""
    stem, ext = os.path.splitext(name)
    short = re.sub("_diffuse$", "", stem, flags=re.IGNORECASE)
    for base in dict.fromkeys((short, stem)):
        for e in dict.fromkeys((ext,) + EXTENSIONS):
            found = folders.find(ge.resolvePath(folder + base + suffix + e))
            if found:
                return folder + found
    return None


def material_ids(everything):
    if everything:
        return [m[0] for m in ge.getMaterials()]
    ids = [m for n in tools.top_level(ge.getSelected()) for c in tools.subtree(n) if ge.getType(c) == "Shape" for m in ge.getNodeMaterials(c)]
    return [m for m in dict.fromkeys(ids) if m is not None]


def main():
    win = ge.Window("Normal- und Specular-Maps zuweisen", width=600, height=530)
    g = win.group("Umfang")
    scope = g.choice("Materialien", ["Der Auswahl und ihrer Kinder", "Der ganzen Szene"], 0 if ge.getSelected() else 1)
    row = g.row()
    use = [row.checkbox("Normal-Maps", True), row.checkbox("Specular-Maps", True)]
    replace = g.checkbox("Auch vorhandene Maps ersetzen", False, tooltip="Sonst nur, wenn keine gesetzt ist oder die gesetzte Datei fehlt")
    g = win.group("Ergebnis")
    report = g.textArea("", readOnly=True, height=200)
    info = win.label("")

    def run(write):
        ids = material_ids(scope.getValue() == 1)
        if not ids:
            info.setValue("Keine Materialien: Objekte auswählen oder die ganze Szene bearbeiten")
            print(info.getValue())
            return
        folders, lines, done, missing, skipped = Folders(), [], [0, 0], 0, 0
        for material in ids:
            m = ge.getMaterial(material)
            diffuse = m["textures"].get("Texture")
            if not diffuse or diffuse.startswith("$"):
                skipped += 1
                continue
            for i, (slot, suffix) in enumerate(MAPS):
                old = m["textures"].get(slot)
                valid = old and (old.startswith("$") or folders.has_exactly(ge.resolvePath(old)))
                if not use[i].getValue() or valid and not replace.getValue():
                    continue
                new = companion(diffuse, suffix, folders)
                if new is None:
                    missing += 1
                    lines.append(f"{m['name']}: keine {suffix}-Datei zu {diffuse}")
                elif new != old:
                    done[i] += 1
                    lines.append(f"{m['name']}: {new}")
                    if write:
                        ge.setMaterialTexture(material, slot, new)
        report.setValue("\n".join(lines))
        verb = "zugewiesen" if write else "gefunden"
        text = f"{len(ids)} Material(ien): {done[0]} Normal- und {done[1]} Specular-Map(s) {verb}, {missing} ohne Datei, {skipped} übersprungen"
        info.setValue(text)
        print(text)

    bar = win.footer()
    bar.button("Schließen", win.close)
    bar.button("Prüfen", lambda: run(False), tooltip="Nur anzeigen, was zugewiesen würde")
    bar.button("Zuweisen", lambda: run(True), primary=True)


main()
