# Python-Regel der prozeduralen Platzierung. Better GE führt sie bei „Regeln ausführen“ aus, die Datei wird jedes Mal
# neu gelesen. Im GIANTS Editor läuft stattdessen die normale Verteilung nach Prozenten.
import betterGE as ge

rule = ge.getPlacementRule()
mask = rule["mask"]        # Name der Maske
preset = rule["preset"]    # Zusammenstellung aus dem Fenster
target = rule["target"]    # Zielgruppe, wird beim nächsten Lauf wieder geleert

# Dasselbe wie die Standardregel: Maske nach Prozenten füllen
if preset["items"]:
    result = ge.scatterInMask(preset, mask)
    print(result["trees"], "Objekte platziert")

# Beispiel: eigene Logik für verstreute Punkte in der Maske, im Schnitt alle 10 m einer
# points = [p for p in ge.getPlacementMaskPoints(mask, 10) if ge.getTerrainSlope(*p) < 15]
# ge.placeTreesAt([{"file": "$data/maps/trees/oak/oak_stage04.i3d"}], points)
