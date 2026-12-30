//! Das Python-Modul `betterGE`, üblicher Import `import betterGE as ge`.
//! Nodes sind ganze Zahlen (interne Node-Ids, gültig bis zur nächsten
//! strukturellen Änderung). `node=None` steht bei den Koordinatenfunktionen für den Weltraum.
//!
//! | Funktion | |
//! |---|---|
//! | `getSelected()` / `setSelection(nodes)` | Auswahl (Auswahlreihenfolge) |
//! | `sortByHierarchy(nodes)` | Baumreihenfolge (Eltern vor Kindern) |
//! | `getRootNodes()`, `getChildren(n)`, `getParent(n)` | Hierarchie (`getParent` → `None` an der Wurzel) |
//! | `getStableId(n)`, `resolveId(key)` | Objektkennung im offenen Dokument, auch nach Umhängen gültig. Gelöscht oder andere Map ergibt None. |
//! | `findByName(name)` | erster Node mit dem Namen oder `None` |
//! | `isNode(n)`, `getIndexPath(n)` | Node existiert noch (z. B. nach Undo), GE-Indexpfad `0>2\|1` |
//! | `duplicate(n)`, `delete(n)` | Kopie samt Kindern direkt hinter `n` (gibt die Kopie zurück), Löschen samt Kindern (`n` auch Liste) |
//! | `duplicateTo(n, matrices, parent=None)` | eine Kopie je Weltmatrix hinter `n` bzw. am Ende von `parent` (gibt die Kopien zurück); viel schneller als einzeln. `parent` als Text: neue TransformGroup dieses Namens neben `n` |
//! | `duplicateManyTo([(n, matrices, parent), ...])` | `duplicateTo` für viele Quellen in einem Schritt, gibt je Quelle `(Kopien, neue Gruppe oder None)` zurück |
//! | `setWorldMatrices(nodes, matrices)` | `setWorldMatrix` für viele Nodes in einem Schritt |
//! | `createTransformGroup(name, parent=None)`, `setParent(n, parent, keepWorld=True)` | Gruppe anlegen, umhängen |
//! | `getVisibility(n)`, `setVisibility(n, visible)` | eigene Sichtbarkeit (`visibility`-Attribut) |
//! | `getClipDistance(n)`, `setClipDistance(n, d)`, `getCombinedClipDistance(n)` | eigene bzw. kombinierte Sichtweite (`(clip, minClip)`, Minimum/Maximum über die Eltern) |
//! | `getShapeType(n)` | `"mesh"`, `"spline"`, `"navMesh"` oder `None` |
//! | `getBoundingSphere(n)` | `(x, y, z, r)` des Meshes in Weltkoordinaten oder `None` |
//! | `getBoundingBox(n)` | `((minX, minY, minZ), (maxX, maxY, maxZ))` aller Meshes des Teilbaums im lokalen Raum von `n` |
//! | `getLocalMatrix(n)`, `getWorldMatrix(n)`, `setLocalMatrix(n, m)`, `setWorldMatrix(n, m)` | 4×4-Matrix als 4 Zeilen (Translation in der letzten Spalte) |
//! | `getName(n)`, `setName(n, name)`, `getType(n)` | Name, XML-Tag (`Shape`, `TransformGroup`, …) |
//! | `getAttribute(n, name)`, `setAttribute(n, name, value)` | XML-Attribut (`value=None` entfernt) |
//! | `getMaterialSlotName(n, subset=0)`, `setMaterialSlotName(n, name, subset=0)` | Material-Slot-Name eines Shape-Subsets (`.i3d.shapes`) |
//! | `getTranslation(n)`, `getRotation(n)`, `getScale(n)` und die entsprechenden Setter | lokale Transformation (Rotation in Grad) |
//! | `getWorldTranslation(n)`, `getWorldRotation(n)` | Weltposition des Pivots; Weltrotation in Grad |
//! | `worldToLocal(n, x, y, z)`, `localToWorld(n, x, y, z)` | Punkte |
//! | `worldDirectionToLocal(n, x, y, z)`, `localDirectionToWorld(n, x, y, z)` | Richtungen |
//! | `hasTerrain()`, `getTerrainHeight(x, z)` | Terrainhöhe an Welt-x/z (`None` außerhalb) |
//! | `getGroundTextures()` | Bodentexturen als `(name, [layer], texel)` (`texel=None`, solange die Weights laden) |
//! | `addGroundTextureFromFile(path)`, `addGroundTextureFromBasegame(name, map="mapUS")` | Bodentextur anlegen (Normal/Height/Displacement und Varianten automatisch), gibt den Namen zurück |
//! | `deleteGroundTexture(name, replacement=None)` | Bodentextur samt Weight-Maps löschen, Fläche → `replacement`; gibt die umverteilten Texel zurück |
//! | `getFoliageLayers()` | je FoliageMultiLayer `(densityMap, typKanäle, zustandsKanäle, maxTypen, [typen])` |
//! | `addFoliageType(name, xml, layer=None, size=2048, type_channels=0)` | FoliageType anlegen; `layer=None` = neue Density Map; Fehler beim Typ-Limit |
//! | `removeFoliageType(name)`, `setFoliageChannels(layer, typeChannels, stateChannels)` | Typ löschen (Indizes rücken nach), Layer umbauen („Limit erhöhen“) |
//! | `setGroundTextureFile(layer, slot, filename)` | `slot` = `diffuse`/`normal`/`height`/`displacement` eines `<Layer>` (`filename=None` entfernt) |
//! | `getRoads()`, `deleteRoad(n)` | Generierungs-Splines des Road Toolkit; löscht Spline und erzeugte Straße |
//! | `createRoad(points, kind="Main", lanes=2, settings=None)` | Straße durch Weltpunkte `[(x, y, z), …]`, geschlossen, wenn der letzte Punkt auf dem ersten liegt; `kind` = `Main`/`Side`/`Track`, `settings` überschreibt die Vorgaben |
//! | `getRoadSettings(n)`, `setRoadSettings(n, settings)` | Einstellungen als dict (Breite, Belag, Linien, Abschnitte, Flicken und Risse in `wear` …); beim Setzen genügen die geänderten Einträge |
//! | `getRoadNetwork()`, `setRoadNetwork(settings)` | Linksverkehr, eigene Beläge (`surfaces`), eigene Pflaster (`pavings`) und Kreuzungseinstellungen (Abbiege- und Zebrastreifen je Zufahrt in `arms`, Mittelinsel `island`: "Paved" oder "Free", eigener Belag `core`, Belag in Kurven `flow`; je Zufahrt `cut`/`soft`/`seam` = Beginn, Übergang und Fuge des Belags, `line` = Randlinie läuft unter dem Dreck eines Feldwegs durch) sowie Belagsübergänge `blending` als dict |
//! | `getPendingRoads()` | Straßen, deren Gelände noch nicht angepasst ist (`generateRoads` steht aus) |
//! | `getRoadJunctions()` | erkannte Kreuzungen als `(Art, (x, z), [(Spline, in Spline-Richtung), …])` |
//! | `generateRoads(nodes=None, ground=True)` | Straßen erzeugen (`None` = alle), `ground=False` lässt das Gelände unberührt; gibt `(Straßen, Kreuzungen, Verkehrs-Splines)` zurück |
//! | `getAssets(search="", folder=None)` | Kaufobjekte und Karten-Props des Basegames bzw. die Assets eines Ordners (Prefabs, Asset-Ordner) als `(name, kategorie, gruppe, pfad)`; `search` versteht auch deutsche Begriffe |
//! | `importModel(path, position=None, scale=1, zUp=False, textures=True, maxTexture=4096, directXNormals=False, lights=False, cameras=False)` | glTF/GLB, FBX oder OBJ importieren, gibt die obersten Nodes zurück. `position=(x, y, z)`: dort steht das Modell, `None` = Koordinaten der Datei. Texturen kommen als DDS nach `assets/` neben die Map |
//! | `insertAsset(path, x, y, z, reference=True)` | Asset an einer Weltposition einfügen (`path` wie aus `getAssets` oder `$data/…`); Dateien von außerhalb des Mods werden neben die Map kopiert. Gibt die neuen Nodes zurück |
//! | `saveAsset(path, nodes=None)` | Nodes (`None` = Auswahl) als eigene i3d speichern, außerhalb des Mods samt Texturen; gibt den Pfad zurück |
//! | `createMod(path, folder, name=None, title="", author="", textures=True)` | Neuen Mod aus einem Fahrzeug oder Gebäude des Basegames anlegen (`path`: dessen XML oder die i3d aus `getAssets`); `textures=False` lässt die Texturen im Basegame. Gibt den Pfad der i3d im Mod zurück |
//! | **Objekte und Eigenschaften** | |
//! | `createObject(kind, name=None, parent=None, position=None)` | Objekt anlegen, `position` in Weltkoordinaten; `kind`: `transformGroup`, `pointLight`, `spotLight`, `directionalLight`, `camera`, `audioSource`, `note`, `splineSurface`, `cube`, `plane`, `sphere`, `cylinder`, `cone`, `pyramid` |
//! | `createHeightManipulator(path, name=None, parent=None, position=None)`, `setHeightManipulatorFile(n, path)` | PP-Höhenmanipulator mit einer Höhen-Map (PNG mit 16-Bit-Graustufen, 1 Pixel = 1 m); Typ, Modus und Rauschen über `setAttribute`/`setProperty` |
//! | `groupNodes(nodes, name="Group")` | Nodes in einer neuen TransformGroup zusammenfassen und diese auswählen, die Weltlage bleibt |
//! | `freezeTransforms(nodes, translation=True, rotation=True, scale=True, keepInstances=True)` | Transformation zurücksetzen und ins Mesh einrechnen, das Aussehen bleibt; gibt `[(Node, Grund), …]` der übersprungenen zurück |
//! | `getNodeByIndexPath(path)`, `getAttributes(n)` | Umkehrung von `getIndexPath`; alle XML-Attribute als dict |
//! | `getProperties(n)`, `getProperty(n, name)`, `setProperty(n, name, value)` | Felder des Attribut-Fensters mit passendem Typ (bool, Zahl, Bitmaske, Text, Farbe) und Standardwert, Namen wie in der i3d (`castsShadows`, `range`, …); Standardwert oder `None` entfernt das Attribut |
//! | `clearVisibilityCondition(n)` | eigene Sichtbarkeitsbedingung entfernen („Parent verwenden“) |
//! | `getRigidBody(n)`, `setRigidBody(n, kind)`, `getMass(n)` | `none`, `static`, `dynamic`, `kinematic`; `(Masse, Schwerpunkt)` oder `None` |
//! | `getCollisionFilter(n)`, `setCollisionFilter(n, group, mask)` | Bitmasken |
//! | `getUserAttributes(n)`, `getUserAttributeType(n, name)`, `setUserAttribute(n, name, value, type=None)`, `removeUserAttribute(n, name)` | Benutzerattribute; ohne `type` bleibt der bisherige Typ bzw. ergibt sich aus dem Wert |
//! | `transferAttributes(source, targets, groups=None)` | Eigenschaften von `source` auf andere Nodes übernehmen; `groups` aus `visibility`, `rigidBody`, `shape`, `material`, `userAttributes`, `transform` (`None` = alle außer `transform`). Gibt je unpassender Gruppe die Zahl der übersprungenen Ziele zurück |
//! | **Splines** | Punkte, Abstände und Längen in Weltkoordinaten (m) |
//! | `createSpline(points, name="spline", parent=None, closed=False, linear=False, onCurve=True)` | Spline durch die Punkte; `onCurve=False`: Punkte sind Control Vertices |
//! | `getSplinePoints(n, onCurve=True)`, `setSplinePoints(n, points, onCurve=True)`, `moveSplinePoint(n, index, x, y, z, onCurve=True)` | Punkte auf der Kurve bzw. Control Vertices; Einfügen und Löschen über die Liste |
//! | `getSplineSurface(n)`, `setSplineSurface(n, numU, numV, points)` | Kontrollpunkte einer Spline-Oberfläche als `(numU, numV, Punkte)`, U läuft zuerst; mindestens 3 × 3 (anlegen mit `createObject("splineSurface")`) |
//! | `isSplineClosed(n)`, `setSplineClosed(n, closed)`, `isSplineLinear(n)`, `setSplineLinear(n, linear)` | die Punkte auf der Kurve bleiben beim Umstellen liegen |
//! | `getSplineLength(n)`, `getSplinePosition(n, distance)`, `getSplineDirection(n, distance)` | `distance` in **Metern** ab dem Anfang (nicht 0–1 wie im GE) |
//! | `sampleSpline(n, spacing, start=0)`, `getNearestSplinePoint(n, x, y, z)` | `[(Position, Richtung), …]`; `(Abstand vom Anfang, Position)` |
//! | `sampleSplineAt(n, distances)`, `getSplinePointDistances(n)` | `[(Position, Richtung), …]` an beliebigen Abständen; Abstand der Punkte aus `getSplinePoints` vom Anfang |
//! | `getParallelSplinePoints(n, offset, spacing=5)` | Punkte daneben als `[(Punkte, geschlossen), …]`, `offset` in m nach rechts (negativ: links); Schleifen in zu engen Kurven sind entfernt, ohne Platz ist die Liste leer |
//! | `alignSplinesToCollision(splines, mask=None, offset=0.01, threshold=0.1, up=2, down=5)` | Punkte auf die oberste Kollision legen, die höchstens `up` m darüber bzw. `down` m darunter liegt; `mask` = Bits oder Namen (`["TERRAIN", "ROAD"]` ohne Angabe). Gibt `(Punkte, verschoben, ohne Treffer)` zurück |
//! | `simplifySplines(splines, tolerance=0.05, linear=None)` | Punkte entfernen, solange der Verlauf höchstens `tolerance` m abweicht; `linear`: in gerade Strecken bzw. Kurve umwandeln. Gibt `(vorher, nachher, Abweichung, übergangene Straßen)` zurück |
//! | `getCollisionHeights(points, mask=None, up=2, down=5)` | Höhe der obersten Kollision je Weltpunkt oder `None`, auch aus Referenzdateien |
//! | `setRiver(n, settings=None)`, `getRiver(n)`, `deleteRiver(n)` | Fluss entlang einer Spline als Wasserfläche mit Simulations- und Spiegelteil. Einstellungen als dict: `width`, `step`, `on_terrain`, `offset`, `smoothing`, `water` (`River`/`Pond`/`Creek`), `flow`, `speed`, `reverse`, `waves`; ein vorhandener Fluss wird ersetzt |
//! | `getSplineState(n)`, `setSplineState(n, state)` | Inhalt einer Spline merken und bitgenau wiederherstellen |
//! | **Gelände und Data Planes** | Punkte als `(x, z)` oder `(x, y, z)`; malende Funktionen geben die geänderten Texel zurück (überlappende Abdrücke zählen mehrfach) |
//! | `getTerrainInfo()`, `getTerrainSlope(x, z)`, `getGroundTextureAt(x, z)` | Lage, Größe und Auflösung als dict; Neigung in Grad; stärkster Textur-Layer |
//! | `sculptTerrain(points, radius, mode="raise", amount=1, height=None, limit=None, drops=50, …)` | je Punkt ein Abdruck: `raise`/`lower` um `amount` Meter, `smooth`, `flatten` auf Welthöhe `height` (`limit="raise"`/`"lower"`: nur anheben/absenken), `erode` |
//! | `getTerrainHeights(x, y, width, height)`, `setTerrainHeights(x, y, rows)` | Welthöhen eines Heightmap-Ausschnitts (Texel) |
//! | `paintGroundTexture(name, points, radius, …)`, `fillGroundTexture(name, polygon, …)` | Bodentextur aus `getGroundTextures` oder einzelner Layer |
//! | `getFoliageAt(x, z)`, `paintFoliage(name, points, radius, state=1, …)`, `fillFoliage(name, polygon, state=1, …)` | `[(Typ, Zustand), …]`; `remove=True` entfernt nur diesen Typ |
//! | `getDataPlanes()`, `getDataPlaneSize(plane)` | alle Info-Layer, Feldboden und Foliage mit Kanalgruppen; `plane` ist überall Name oder `id` daraus |
//! | `getDataPlaneValue(plane, x, z, group=None)`, `setDataPlaneValue(plane, x, z, value, group=None)` | ein Pixel; `group` = Kanalgruppe (`"GroundType"`), sonst alle Kanäle |
//! | `paintDataPlane(plane, value, points, radius, group=None, …)`, `fillDataPlane(plane, value, polygon, group=None, …)` | Werte malen; `remove=True` setzt nur Pixel mit diesem Wert auf 0 |
//! | `getDataPlanePixels(plane, x, y, width, height, group=None)`, `setDataPlanePixels(plane, x, y, rows, group=None)` | Ausschnitt in Pixeln, zeilenweise |
//! | gemeinsame Pinsel-Optionen | `strength`, `hardness` (0–1), `shape` (`round`/`square`), `connect=True` (Punkte zu einem Strich verbinden), `noise=(frequenz, beständigkeit, oktaven)`, `seed` |
//! | gemeinsame Einschränkungen (nicht bei `sculptTerrain`) | `slope=(von, bis)` in Grad, `onTexture=name`, `onFoliage=name`; `remove=True` entfernt |
//! | **Meshes** | nur lesend |
//! | `getMeshInfo(n)` | Kennzahlen eines Mesh-Shapes als dict: `vertices`, `triangles`, `subsets` (mit Material), `uvSets`, `bones`, `boundsMin`/`boundsMax`, `collision`, `optionNames`, `checks` (Befunde mit Anzahl) … |
//! | `getMeshChecks(n)` | Prüfungen des Mesh-Viewers: `problem` (`degenerateTriangle`, `missingUvs`, `uvOutside`, `unusedVertex`, …), `severity` (`hint`/`warning`/`error`), `text`, `element` (`vertex`/`triangle`), `items` (Nummern der Stellen) |
//! | `createNavMesh(name="NavMesh", target=None, **options)` | Navigationsmesh wie im GE erzeugen, `target` ersetzt ein vorhandenes. Optionen: `animal` (`COW`, `PIG`, `SHEEP`, `HORSE`, `CHICKEN`: Größe der Tierart, Zellgröße 0.15, Kantenfehler 0.1 und Maske 0xfe wie im Basegame), `cellSize` 0.3, `cellHeight` 0.2, `agentHeight` 2, `agentRadius` 0.3, `maxClimb` 0.9, `maxSlope` 45 (Grad), `minRegionSize` 25 und `mergeRegionSize` 20 (m²), `maxEdgeLength` 12, `maxEdgeError` 1.5 (Zellen), `mask` 0xff (`buildNavMeshMask` der Shapes), `nodes` (nur diese samt Kindern), `terrain` True, `terrainStep` 1/2/4/8, `infoLayer` und `infoChannels` (Terrain nur, wo eines der Bits gesetzt ist) |
//! | `getNavMesh(n)` | dict mit `vertices` (Welt), `polygons`, `neighbours` (`None` = Rand), `cellSize`, `cellHeight` |
//! | **Flächen** | Streifen entlang von Splines oder ganze Karte; jeder Texel wird genau einmal bearbeitet, auch in engen Kurven |
//! | `shapeTerrainAlongSpline(splines, width, falloff=0, offset=0, limit=None)` | Gelände auf Splinehöhe + `offset`, je Seite über `falloff` m weich auslaufend; `limit="raise"`/`"lower"`: nur anheben/absenken |
//! | `paintGroundTextureArea(name, …)`, `paintFoliageArea(name, state=1, …)`, `paintDataPlaneArea(plane, value, group=None, …)` | Fläche malen; `remove=True` entfernt |
//! | Optionen: Streifen | `splines` (Node oder Liste, ohne = ganze Karte), `inner`/`outer` = Abstand von der Spline in m, `side` (`both`/`left`/`right`), `fray` = Rand um so viele Meter ausfransen |
//! | Optionen: Zufall | `share=(von, bis)` zwischen 0 und 1 = Anteil der Fläche, `patch` = Fleckgröße in m (0 = einzelne Texel), `seed`; aneinandergrenzende `share` mit gleichem `seed` und `patch` überdecken sich nicht |
//! | Optionen: Einschränkung | `onPlane`/`notOnPlane` = `[(plane, group, value), …]` (alle müssen bzw. keine darf gelten; ohne `group` heißt `value=None`: nicht 0), `slope`, `onTexture`, `onFoliage` wie beim Pinsel |
//! | **Prozedurale Platzierung** | `preset` = Liste von Einträgen oder dict mit `items`, `name`, `density` und `patch` (je dict mit `trees`/`foliage`/`textures`; Prozent bzw. Fleckgröße in m), `slope=(von, bis)`, `seed`. Eintrag: `{"file": "$data/…i3d", "percent": 60, "spacing": 6, "scale": (0.9, 1.1)}`, `{"foliage": name, "state": 1, "percent": 40}` oder `{"texture": name, "percent": 30}` (auch CombinedLayer); Anteile gelten je Art |
//! | `placeProcedural(preset, points, radius, hardness=1, connect=False, target=None, fields=False, replaceFoliage=True, remove=False)` | ohne Maske verteilen; Bäume kommen in die TransformGroup `target` (`procGenGroup`), `fields=True` platziert auch auf Feldern, `remove=True` entfernt. Gibt dict mit `trees`, `removedTrees`, `foliage`, `textures`, `skipped` zurück |
//! | `getPlacementTrees()` | Bäume des Basegames als dicts mit `file`, `label`, `species` |
//! | `getPlacementMasks()`, `createPlacementMask(name)`, `deletePlacementMask(name)`, `paintPlacementMask(name, points, radius, remove=False, hardness=1, connect=False)` | Masken wie im GE; Löschen nimmt auch ihre Regeln mit |
//! | `getPlacementRules()`, `createPlacementRule(mask, preset=None, python=None)`, `setPlacementRule(index, mask=None, preset=None, enabled=None, python=None)`, `deletePlacementRule(index)` | Regeln in Ausführungsreihenfolge, `index` ab 0; `python` = eigenes Skript neben der Map (`""` entfernt es) |
//! | `runPlacementRules(clear=True, target=None, fields=False)` | alle eingeschalteten Regeln ausführen; `clear` räumt vorher in ihren Masken auf |
//! | `scatterInMask(preset, mask, target=None, fields=None)` | Maske nach Prozenten füllen, ganz ohne Regel; Ergebnis wie bei `placeProcedural` |
//! | `placeTreesAt(preset, points, target=None)` | an jeden Punkt genau ein Baum bzw. Objekt, die Art nach Prozenten gewählt; Dichte, Abstand und Sperren gelten hier nicht. Gibt die Anzahl zurück |
//! | `getPlacementMaskAt(mask, x, z)`, `getPlacementMaskPoints(mask, spacing, jitter=1, seed=1)` | Stärke 0–1; zufällig verstreute `[(x, z), …]` in der Maske, je Rasterzelle der Größe `spacing` höchstens ein Punkt (`jitter=0`: gerades Raster) |
//! | `getPlacementRule()` | nur im Python-Skript einer Regel: dict mit `name`, `mask`, `preset` (Zusammenstellung aus dem Fenster) und `target`. Was in die TransformGroup `target` kommt, räumt der nächste Lauf wieder weg |
//! | **Felder und Dateien** | |
//! | `getFields()`, `getFieldPoints(n)` | Felder des Field Toolkit; Eckpunkte in Weltkoordinaten |
//! | `createField(points, name=None, simplify=0)`, `paintFieldGround(fields, value=2)` | Feld aus Weltpunkten auf dem Terrain (`simplify` = Fläche in m², unter der eine Ecke wegfällt); Feldboden im Polygon malen |
//! | `convertOldFields(nodes=None, tolerance=1.5, gap=1, islands=True, deleteOld=False)` | Felder aus FS19/FS22 (`fieldDimensions`) in Polygone umwandeln, ohne `nodes` alle; gibt die neuen Felder zurück |
//! | `getMapPath()`, `resolvePath(filename)` | Pfad der geöffneten i3d; Dateiname aus der i3d als absoluter Pfad |
//! | **Map-Prüfung** | rechnet sofort, bei großen Maps einige Sekunden |
//! | `checkMap(checks=None)` | Befunde als dicts mit `check`, `severity` (`info`/`warning`/`error`), `node`, `text`, `position`, `offset` (m über dem Boden); `checks` aus `trees`, `decals`, `startPoint`, `trafficSplines`, `parkedCars`, `rigidBodies` |
//! | `countTrees()` | Bäume je Art als dict, auch die in referenzierten i3ds |
//! | `placeOnGround(nodes=None)` | schwebende Bäume, Decals und Parkplätze auf den Boden setzen (`None` = alle gefundenen), gibt die Anzahl zurück |
//! | `getStartPoint()`, `createStartPoint(x, z)` | Startpunkt neuer Spielstände |
//! | **Gebäude der Map** | Node, `uniqueId` und Eintrag in der `placeables.xml`; geschrieben wird mit der Map |
//! | `getPlaceables()` | gesetzte Gebäude als dicts mit `node`, `name`, `uniqueId`, `xmlFilename` |
//! | `placePlaceable(xml, x, y, z, yaw=0, reference=True)` | Gebäude aus seiner XML setzen (`yaw` in Grad), `reference=False` importiert die Objekte |
//! | `duplicatePlaceable(node)` | Kopie an derselben Stelle mit neuer `uniqueId` und den Einstellungen des Eintrags |
//! | `checkPlaceables()` | Befunde als `(severity, text, node)` |
//! | `completePlaceables()`, `removeOrphanedPlaceables()` | fehlende IDs und Einträge ergänzen → `(ids, entries)`; Einträge ohne Gebäude löschen → Anzahl |
//! | `getPlaceablesFile()` | Pfad der `placeables.xml` oder `None` |
//! | `getBuildBoundary()`, `setBuildBoundary(points=None)` | Baugrenze als `[(x, z), …]` in der Map-XML, `None` = keine |
//! | **Gebäude-Lichter** | `<lights>` der Gebäude-XML; ist keine zugeordnet, wird sie wie im Placeable Toolkit gesucht |
//! | `getLights()` | dict mit `lamps`, `realLights`, `shapes`, `groups` und `problems` |
//! | `addLightGroup(switch="trigger", trigger=None)` | Neue Gruppe (`trigger`/`time`/`night`); gibt ihre Nummer zurück |
//! | `addLamps(nodes, filename=None, group=1, color=None)` | Lampe je Node (`$data/shared/assets/lights/…xml`); vorhandene wechseln Typ und Gruppe |
//! | `createRealLights(group=1, settings=None)` | Spots und Punktlichter für die Lampen der Gruppe; `settings`: `direction` (`Down`/`Lamp`/`Forward`), `offset`, `high_color`, `high_range`, `cone`, `drop_off`, `low_color`, `low_range`, `low_below`, `fill`, `clip_distance`. Ein erneuter Aufruf ersetzt sie |
//! | **Materialien** | |
//! | `getMaterials()`, `getMaterial(id)` | `[(Id, Name), …]`; dict mit Attributen, Texturen, Shader und Parametern |
//! | `getNodeMaterials(n)`, `setNodeMaterial(n, material, subset=0)` | Material je Subset |
//! | `createMaterial(name, copyFrom=None)`, `replaceMaterial(old, new)`, `deleteMaterial(id)` | anlegen/kopieren, überall ersetzen, unbenutztes löschen |
//! | `setMaterialAttribute(id, name, value)`, `setMaterialTexture(id, slot, filename)` | XML-Attribut; Slot `Texture`, `Normalmap`, `Glossmap`, `Emissivemap`, … (`None` entfernt) |
//! | `autocompleteMaterial(id)` | sucht zur Diffuse Map die passende Normal und Specular Map im selben Ordner, sonst Standardtextur; gibt die gesetzten als dict zurück |
//! | `setMaterialShader(id, filename, variation=None)`, `setMaterialParameter(id, name, value)`, `setMaterialCustomMap(id, name, filename)` | Shader, seine Parameter und Texturen |
//! | `getInstanceParameters(n)`, `setInstanceParameter(n, name, value, subset=0)` | Shader-Parameter nur eines Shapes |
//! | **Mod-Daten** | `modDesc.xml` und Shop-XMLs des Mods, zu dem die offene i3d gehört; geschrieben wird beim Speichern der Map |
//! | `getModData()` | dict mit `name`, `path`, `descVersion`, `author`, `version`, `icon`, `multiplayer`, `title`/`description` je Sprache, `storeItems` (`xml`, `name`, `price`, `category`, `image`) und `maps` |
//! | `setModValue(key, value)`, `setModText(kind, language, text)` | `author`, `version`, `descVersion`, `icon`, `multiplayer`; `title` oder `description` (`None` entfernt die Sprache) |
//! | `addStoreItem(xml)`, `removeStoreItem(xml)`, `setStoreValue(xml, key, value, language="")` | Pfade ab dem Mod-Ordner; `name`, `price`, `category`, `image` |
//! | `addModMap(id, configFilename="")`, `removeModMap(id)` | Map-Einträge |
//! | `checkMod()` | fehlende Dateien, Groß-/Kleinschreibung, Pflichtangaben als `[("error"/"warning", Text, Datei), …]` |
//! | `packMod(path, overwrite=False)` | gespeicherten Stand als ZIP packen, gibt die Zahl der Dateien zurück |
//! | **Animationen** | Clips der `.i3d.anim`; Zeiten in **Millisekunden**, Winkel in Grad, Werte lokal. `set` ist nur bei gleichnamigen Clips nötig |
//! | `getAnimationClips()` | `[(Set, Clip, Dauer), …]` |
//! | `createAnimationClip(clip, duration, set="characterSet")`, `deleteAnimationClip(clip, set=None)`, `setAnimationClipDuration(clip, duration, set=None)` | Clip anlegen, löschen, Dauer ändern (Keyframes bleiben an ihren Zeiten) |
//! | `getAnimatedNodes(clip, set=None)`, `getKeyframes(clip, n, set=None)` | Nodes mit Keyframes; Keyframes als dicts mit `time`, `translation`, `rotation`, `scale` (nur animierte Werte) |
//! | `setKeyframe(clip, n, time, translation=None, rotation=None, scale=None, set=None)` | setzen oder ändern; ohne Werte gilt die aktuelle Lage von `n` |
//! | `moveKeyframe(clip, n, time, newTime, set=None)`, `deleteKeyframe(clip, n, time=None, set=None)` | verschieben, löschen (`time=None`: alle von `n`) |
//! | `getAnimationPose(clip, time, set=None)` | `[(Node, Translation, Rotation, Skalierung), …]`, die Szene bleibt unverändert |
//! | **Umgebung** | Uhrzeit, Jahreszeit und Wetter der Ansicht (Fenster „Umgebung“). Die Map bleibt unverändert |
//! | `getEnvironment()` | dict mit `enabled`, `hour`, `month`, `day`, `season`, `weather`, `clouds`, `rain`, `fog`, `wind`, `windDirection`, `snow`, `wetness`, `latitude`, `source`, `filename`, `problems` |
//! | `setEnvironment(enabled=None, hour=None, month=None, day=None, weather=None, clouds=None, rain=None, fog=None, wind=None, windDirection=None, snow=None, wetness=None)` | nur genannte Werte; `weather` = `SUN`, `CLOUDY`, `RAIN`, `HAIL`, `SNOW`; `clouds`/`rain` = Name oder `(von, nach, Anteil)`, `rain=""` = trocken |
//! | `getEnvironmentPresets(kind)`, `getEnvironmentPreset(kind, name)`, `setEnvironmentPreset(kind, name, key, value)` | Voreinstellungen der `environment.xml`, `kind` = `"clouds"` oder `"rain"` |
//! | `saveEnvironment()`, `revertEnvironment()` | geänderte Voreinstellungen in die Datei der Map schreiben bzw. verwerfen |
//! | **Icons** | gezeichnet und gespeichert wird, sobald das Skript fertig ist; das Ergebnis steht im Log |
//! | `renderIcon(path, nodes=None, kind="store", overwrite=False, …)` | Shop-Bild (`store`) oder Mod-Icon (`mod`) der Nodes samt Kindern bzw. der ganzen i3d; `path` endet auf `.dds` oder `.png`, relativ zur i3d. Gibt den vollen Pfad zurück |
//! | Optionen zu `renderIcon` | `cameraY=-226`, `cameraX=-4`, `fov`, `light`, `lightSide`, `lightHeight`, `shadows`, `shadowStrength` (%), `center`, `autoHeight`, `margin` (%), `offset=(rechts, oben)` (%), `renderSize=2048`, `size=512`, `background` (`None` = durchsichtig, `(r, g, b)` oder Bilddatei) |
//! | `getIconFiles()` | Icon-Dateien aus den XMLs des Mods zur offenen i3d als `[("store" oder "mod", Pfad), …]` |
//! | **Config-Preview** | |
//! | `setConfigPreview(enabled=True, xml=None, configs=None, colors=None, brand=None, tire=None, fold=None, pipe=None)` | Fahrzeugkonfiguration am offenen Modell zeigen, die i3d bleibt unverändert. `configs` = `{"wheelConfiguration": 2}` (ab 1), `colors` = `{"rimColorConfiguration": "CLAAS_GREEN1"}` oder lineares RGB `(0.5, 0, 0)`, `brand`/`tire` = Reifenhersteller und -modell (`"TRELLEBORG"`, `"TM900"`), `fold`/`pipe` von 0 (Transport) bis 1 (Arbeit) |
//! | **Oberfläche** | |
//! | `Window(title, width=None, height=None, onClose=None)` | Skriptfenster mit Widgets und Callbacks (siehe [`crate::ui`] / `ui.py`) |
//! | `setClipboard(text)` | Text in die Zwischenablage legen |
//!
//! `import betterGE_tools` stellt die Bausteine der mitgelieferten Skripte bereit (Vektoren, Quellen, Vorschau), siehe `tools.py`.

use std::cell::Cell;

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::wrap_pyfunction;
use scene::glam::{Mat4, Vec3};
use scene::{Command, NodeId, SceneError, Transform};

use crate::sandbox::{check_read, check_write};
use crate::Context;

/// `register` eines Untermoduls: die genannten Funktionen in `betterGE` eintragen.
macro_rules! functions {
    ($($f:ident),* $(,)?) => {
        pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
            $( m.add_function(wrap_pyfunction!($f, m)?)?; )*
            Ok(())
        }
    };
}

mod areas;
mod buildings;
mod checks;
mod fields;
#[allow(non_snake_case)]
pub(crate) mod icons;
#[allow(non_snake_case)]
mod animation;
#[allow(non_snake_case)]
mod environment;
#[allow(non_snake_case)]
mod materials;
mod mod_data;
mod meshes;
mod navmeshes;
mod placeables;
mod objects;
#[allow(non_snake_case)]
pub(crate) mod procedural;
#[allow(non_snake_case)]
mod splines;
#[allow(non_snake_case)]
mod terrain;

thread_local! {
    static CTX: Cell<*mut Context<'static>> = const { Cell::new(std::ptr::null_mut()) };
}

/// Macht `ctx` für die Modulfunktionen verfügbar, solange `f` läuft.
pub(crate) fn with_context<R>(mut ctx: Context<'_>, f: impl FnOnce() -> R) -> R {
    struct Reset(*mut Context<'static>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CTX.with(|c| c.set(self.0));
        }
    }
    // Lebensdauer wird gelöscht; der Zeiger ist nur innerhalb dieses Aufrufs gesetzt.
    let ptr = (&mut ctx as *mut Context<'_>).cast::<Context<'static>>();
    let _reset = Reset(CTX.with(|c| c.replace(ptr)));
    f()
}

fn ctx<R>(f: impl FnOnce(&mut Context<'_>) -> PyResult<R>) -> PyResult<R> {
    let p = CTX.with(|c| c.get());
    if p.is_null() {
        return Err(PyRuntimeError::new_err("Better GE: no I3D open in the current Python context"));
    }
    // SAFETY: gesetzt von `with_context` für die Dauer des Skriptlaufs (gleicher Thread, keine Rekursion).
    f(unsafe { &mut *p })
}

fn node(c: &Context<'_>, n: usize) -> PyResult<NodeId> {
    let id = NodeId::from_index(n);
    if c.map.is_node(id) {
        Ok(id)
    } else {
        Err(PyValueError::new_err(format!("{n} is not a scene node")))
    }
}

/// Skripte bekommen Texte unabhängig von der Oberfläche auf Englisch.
fn english(text: impl AsRef<str>) -> String {
    i18n::english(text.as_ref()).into_owned()
}

fn err(e: SceneError) -> PyErr {
    PyRuntimeError::new_err(english(e.to_string()))
}

type V3 = (f32, f32, f32);

fn v3(v: Vec3) -> V3 {
    (v.x, v.y, v.z)
}

/// Weltmatrix eines Nodes; `None` = Welt.
fn frame(c: &Context<'_>, n: Option<usize>) -> PyResult<Mat4> {
    match n {
        None => Ok(Mat4::IDENTITY),
        Some(n) => {
            let id = node(c, n)?;
            Ok(c.map.world_matrix(id).unwrap_or(Mat4::IDENTITY))
        }
    }
}

// ------------------------------------------------------------------ Auswahl/Hierarchie

#[pyfunction(name = "getSelected")]
fn get_selection() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.selection.nodes().iter().filter(|&&n| c.map.is_node(n)).map(|n| n.index()).collect()))
}

#[pyfunction(name = "setSelection")]
fn set_selection(nodes: Vec<usize>) -> PyResult<()> {
    ctx(|c| {
        let ids = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        c.map.selection.set(ids);
        Ok(())
    })
}

#[pyfunction(name = "sortByHierarchy")]
fn sort_by_hierarchy(nodes: Vec<usize>) -> PyResult<Vec<usize>> {
    ctx(|c| {
        let set = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<std::collections::HashSet<_>>>()?;
        Ok(c.map.nodes().iter().filter(|n| set.contains(n)).map(|n| n.index()).collect())
    })
}

#[pyfunction(name = "getRootNodes")]
fn get_root_nodes() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.roots().iter().map(|n| n.index()).collect()))
}

#[pyfunction(name = "getChildren")]
fn get_children(n: usize) -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.children(node(c, n)?).iter().map(|n| n.index()).collect()))
}

#[pyfunction(name = "getParent")]
fn get_parent(n: usize) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.parent(node(c, n)?).filter(|&p| c.map.is_node(p)).map(|p| p.index())))
}

#[pyfunction(name = "getStableId")]
fn get_stable_id(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.stable_id(node(c, n)?)))
}

#[pyfunction(name = "resolveId")]
fn resolve_id(key: &str) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.resolve_id(key).map(|id| id.index())))
}

#[pyfunction(name = "findByName")]
fn find_by_name(name: &str) -> PyResult<Option<usize>> {
    ctx(|c| Ok(c.map.find_by_name(name).map(|n| n.index())))
}

#[pyfunction(name = "getName")]
fn get_name(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.name(node(c, n)?)))
}

#[pyfunction(name = "setName")]
fn set_name(n: usize, name: String) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        c.map.execute(Command::Rename { node, name }).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "getType")]
fn get_type(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.tag(node(c, n)?).to_string()))
}

#[pyfunction(name = "getAttribute")]
fn get_attribute(n: usize, name: &str) -> PyResult<Option<String>> {
    ctx(|c| Ok(c.map.attr(node(c, n)?, name)))
}

#[pyfunction(name = "setAttribute")]
#[pyo3(signature = (n, name, value))]
fn set_attribute(n: usize, name: String, value: Option<String>) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        c.map.execute(Command::SetAttribute { node, name, value }).map(|_| ()).map_err(err)
    })
}

fn shape_id(c: &Context<'_>, n: usize) -> PyResult<u32> {
    let node = node(c, n)?;
    c.map
        .shape_id(node)
        .ok_or_else(|| PyValueError::new_err(format!("{} has no shapeId", c.map.name(node))))
}

#[pyfunction(name = "getMaterialSlotName")]
#[pyo3(signature = (n, subset=0))]
fn get_material_slot_name(n: usize, subset: usize) -> PyResult<String> {
    ctx(|c| {
        let id = shape_id(c, n)?;
        c.map
            .material_slot_name(id, subset)
            .map(str::to_string)
            .ok_or_else(|| PyValueError::new_err(format!("shapeId {id}: no subset {subset} (or shapes version < 9)")))
    })
}

#[pyfunction(name = "setMaterialSlotName")]
#[pyo3(signature = (n, name, subset=0))]
fn set_material_slot_name(n: usize, name: String, subset: usize) -> PyResult<()> {
    ctx(|c| {
        let id = shape_id(c, n)?;
        c.map.set_material_slot_name(id, subset, &name).map_err(err)
    })
}

// ------------------------------------------------------------------ Transformation

fn edit_transform(n: usize, f: impl FnOnce(&mut scene::Transform)) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        let mut transform = c.map.local_transform(node);
        f(&mut transform);
        c.map.execute(Command::SetTransform { node, transform }).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "getTranslation")]
fn get_translation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).translation)))
}

#[pyfunction(name = "setTranslation")]
fn set_translation(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.translation = Vec3::new(x, y, z))
}

#[pyfunction(name = "getRotation")]
fn get_rotation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).rotation_deg)))
}

#[pyfunction(name = "setRotation")]
fn set_rotation(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.rotation_deg = Vec3::new(x, y, z))
}

#[pyfunction(name = "getScale")]
fn get_scale(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(c.map.local_transform(node(c, n)?).scale)))
}

#[pyfunction(name = "setScale")]
fn set_scale(n: usize, x: f32, y: f32, z: f32) -> PyResult<()> {
    edit_transform(n, |t| t.scale = Vec3::new(x, y, z))
}

#[pyfunction(name = "getWorldTranslation")]
fn get_world_translation(n: usize) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, Some(n))?.w_axis.truncate())))
}

/// Weltrotation in Grad.
#[pyfunction(name = "getWorldRotation")]
fn get_world_rotation(n: usize) -> PyResult<V3> {
    ctx(|c| {
        let r = transform_of(frame(c, Some(n))?)?.rotation_deg;
        // Dieselbe Drehung hat zwei Schreibweisen; ohne Kippen um 180° ist sie lesbarer
        let wrap = |v: f32| (v + 180.0).rem_euclid(360.0) - 180.0;
        let flipped = r.x.abs() > 90.0 && r.z.abs() > 90.0;
        Ok(v3(if flipped { Vec3::new(wrap(r.x + 180.0), wrap(180.0 - r.y), wrap(r.z + 180.0)) } else { r }))
    })
}

#[pyfunction(name = "worldToLocal")]
fn world_to_local(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.inverse().transform_point3(Vec3::new(x, y, z)))))
}

#[pyfunction(name = "localToWorld")]
fn local_to_world(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.transform_point3(Vec3::new(x, y, z)))))
}

#[pyfunction(name = "worldDirectionToLocal")]
fn world_direction_to_local(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.inverse().transform_vector3(Vec3::new(x, y, z)))))
}

#[pyfunction(name = "localDirectionToWorld")]
fn local_direction_to_world(n: Option<usize>, x: f32, y: f32, z: f32) -> PyResult<V3> {
    ctx(|c| Ok(v3(frame(c, n)?.transform_vector3(Vec3::new(x, y, z)))))
}

// ------------------------------------------------------------------ Struktur

#[pyfunction(name = "isNode")]
fn is_node(n: usize) -> PyResult<bool> {
    ctx(|c| Ok(u32::try_from(n).is_ok() && c.map.is_node(NodeId::from_index(n))))
}

#[pyfunction(name = "getIndexPath")]
fn get_index_path(n: usize) -> PyResult<String> {
    ctx(|c| Ok(c.map.index_path(node(c, n)?).unwrap_or_default()))
}

#[pyfunction(name = "duplicate")]
fn duplicate(n: usize) -> PyResult<usize> {
    ctx(|c| {
        let node = node(c, n)?;
        let clipboard = c.map.copy_subtrees(&[node]).map_err(err)?;
        let parent = c.map.parent(node);
        let created = c.map.insert_copies("Duplicate", &clipboard, &[(parent, Some(node))]).map_err(err)?;
        created.first().map(|n| n.index()).ok_or_else(|| PyRuntimeError::new_err("Copy failed"))
    })
}

/// Ziel von Kopien: ein vorhandener Node oder der Name einer neuen TransformGroup neben der Quelle.
#[derive(FromPyObject)]
enum CopyTarget {
    Node(usize),
    NewGroup(String),
}

type CopyItem = (usize, Vec<Rows>, Option<CopyTarget>);

/// Kopien mit den angegebenen Weltmatrizen direkt hinter der Quelle bzw. am Ende des Ziels.
#[pyfunction(name = "duplicateTo")]
#[pyo3(signature = (n, matrices, parent=None))]
fn duplicate_to(n: usize, matrices: Vec<Rows>, parent: Option<CopyTarget>) -> PyResult<Vec<usize>> {
    ctx(|c| Ok(copy_placed(c, vec![(n, matrices, parent)])?.remove(0).0))
}

/// `duplicateTo` für viele Quellen in einem Schritt: je Quelle (Kopien, neue Gruppe).
#[pyfunction(name = "duplicateManyTo")]
fn duplicate_many_to(items: Vec<CopyItem>) -> PyResult<Vec<(Vec<usize>, Option<usize>)>> {
    ctx(|c| copy_placed(c, items))
}

fn copy_placed(c: &mut Context<'_>, items: Vec<CopyItem>) -> PyResult<Vec<(Vec<usize>, Option<usize>)>> {
    let mut copies = Vec::with_capacity(items.len());
    let mut groups = Vec::new();
    for (n, matrices, target) in items {
        let source = node(c, n)?;
        let matrices: Vec<Mat4> = matrices.into_iter().map(from_rows).collect();
        matrices.iter().try_for_each(|&m| transform_of(m).map(|_| ()))?;
        let (parent, after) = match &target {
            Some(CopyTarget::Node(p)) => (Some(node(c, *p)?), None),
            Some(CopyTarget::NewGroup(_)) => (None, None),
            None => (c.map.parent(source), Some(source)),
        };
        if let Some(CopyTarget::NewGroup(name)) = target {
            let parent = scene::NewParent::Node(c.map.parent(source));
            groups.push((copies.len(), scene::NewNode { parent, tag: "TransformGroup".into(), attrs: vec![("name".into(), name)] }));
        }
        copies.push(scene::PlacedCopies { source, parent, after, matrices });
    }
    c.map
        .with_transaction(t!("Duplicate"), |map| {
            let nodes: Vec<_> = groups.iter().map(|g| g.1.clone()).collect();
            let mut new = vec![None; copies.len()];
            for ((i, _), group) in groups.iter().zip(map.create_nodes(t!("Duplicate"), &nodes)?) {
                copies[*i].parent = Some(group);
                new[*i] = Some(group.index());
            }
            let created = map.insert_placed(t!("Duplicate"), &copies)?;
            Ok::<_, SceneError>(created.into_iter().map(|c| c.into_iter().map(|n| n.index()).collect()).zip(new).collect())
        })
        .map_err(err)
}

#[derive(FromPyObject)]
enum OneOrMany {
    One(usize),
    Many(Vec<usize>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<usize> {
        match self {
            OneOrMany::One(n) => vec![n],
            OneOrMany::Many(list) => list,
        }
    }
}

/// `n`: ein Node oder eine Liste. Viele Nodes in einem Aufruf zu löschen ist viel schneller als einzeln.
#[pyfunction(name = "delete")]
fn delete(n: OneOrMany) -> PyResult<()> {
    ctx(|c| {
        let nodes = n.into_vec().into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        if nodes.is_empty() {
            return Ok(());
        }
        c.map.execute(Command::DeleteNodes { nodes }).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "createTransformGroup")]
#[pyo3(signature = (name, parent=None))]
fn create_transform_group(name: String, parent: Option<usize>) -> PyResult<usize> {
    ctx(|c| {
        let parent = parent.map(|p| node(c, p)).transpose()?;
        let cmd = Command::CreateNode { parent, index: None, tag: "TransformGroup".into(), attrs: vec![("name".into(), name)] };
        let out = c.map.execute(cmd).map_err(err)?;
        out.created.map(|n| n.index()).ok_or_else(|| PyRuntimeError::new_err("Group not created"))
    })
}

#[pyfunction(name = "setParent")]
#[pyo3(signature = (n, parent, keepWorld=true))]
#[allow(non_snake_case)]
fn set_parent(n: usize, parent: Option<usize>, keepWorld: bool) -> PyResult<()> {
    ctx(|c| {
        let new_parent = parent.map(|p| node(c, p)).transpose()?;
        let node = node(c, n)?;
        c.map.execute(Command::MoveNode { node, new_parent, index: None, keep_world: keepWorld }).map(|_| ()).map_err(err)
    })
}

// ------------------------------------------------------------------ Sichtbarkeit / Sichtweite

#[pyfunction(name = "getVisibility")]
fn get_visibility(n: usize) -> PyResult<bool> {
    ctx(|c| Ok(c.map.own_visibility(node(c, n)?)))
}

#[pyfunction(name = "setVisibility")]
fn set_visibility(n: usize, visible: bool) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        if c.map.own_visibility(node) == visible {
            return Ok(());
        }
        c.map.execute(Command::SetVisibility { node, visible }).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "getClipDistance")]
fn get_clip_distance(n: usize) -> PyResult<f64> {
    ctx(|c| {
        let v = c.map.attr(node(c, n)?, "clipDistance").and_then(|v| v.trim().parse().ok());
        Ok(v.unwrap_or(scene::attributes::DEFAULT_CLIP_DISTANCE))
    })
}

/// Wie das Attributfeld: der Standardwert 1000000 entfernt das Attribut.
#[pyfunction(name = "setClipDistance")]
fn set_clip_distance(n: usize, distance: f64) -> PyResult<()> {
    if !distance.is_finite() || distance < 0.0 {
        return Err(PyValueError::new_err(format!("invalid clip distance {distance}")));
    }
    ctx(|c| {
        let node = node(c, n)?;
        let spec = scene::attributes::field("clipDistance").expect("clipDistance-Feld");
        let cmd = c.map.field_command(node, spec, &scene::attributes::FieldValue::Num(distance));
        if let Command::SetAttribute { value, .. } = &cmd {
            if *value == c.map.attr(node, "clipDistance") {
                return Ok(());
            }
        }
        c.map.execute(cmd).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "getCombinedClipDistance")]
fn get_combined_clip_distance(n: usize) -> PyResult<(f64, f64)> {
    ctx(|c| {
        let v = c.map.combined_values(node(c, n)?);
        Ok((v.clip_distance, v.min_clip_distance))
    })
}

// ------------------------------------------------------------------ Geometrie

fn mesh_of<'a>(c: &'a Context<'_>, id: NodeId) -> Option<&'a shapes::Mesh> {
    if c.map.tag(id) != "Shape" {
        return None;
    }
    c.map.mesh(id)
}

#[pyfunction(name = "getShapeType")]
fn get_shape_type(n: usize) -> PyResult<Option<&'static str>> {
    ctx(|c| {
        let id = node(c, n)?;
        if c.map.tag(id) != "Shape" {
            return Ok(None);
        }
        let Some(sid) = c.map.shape_id(id) else { return Ok(None) };
        Ok(match c.map.shape_entity(sid) {
            Some(shapes::Entity::Mesh(_)) => Some("mesh"),
            Some(shapes::Entity::Spline(_)) => Some("spline"),
            Some(shapes::Entity::NavMesh(_)) => Some("navMesh"),
            _ => None,
        })
    })
}

#[pyfunction(name = "getBoundingSphere")]
fn get_bounding_sphere(n: usize) -> PyResult<Option<(f32, f32, f32, f32)>> {
    ctx(|c| {
        let id = node(c, n)?;
        let Some(mesh) = mesh_of(c, id) else { return Ok(None) };
        let [x, y, z, r] = match mesh.bounding_sphere {
            Some(s) => s,
            None => {
                let Some((min, max)) = aabb(&mesh.positions) else { return Ok(None) };
                let center = (min + max) * 0.5;
                let r = mesh.positions.iter().map(|p| Vec3::from(*p).distance(center)).fold(0.0, f32::max);
                [center.x, center.y, center.z, r]
            }
        };
        let m = frame(c, Some(n))?;
        let center = m.transform_point3(Vec3::new(x, y, z));
        let s = m.x_axis.truncate().length().max(m.y_axis.truncate().length()).max(m.z_axis.truncate().length());
        Ok(Some((center.x, center.y, center.z, r * s)))
    })
}

fn aabb(points: &[[f32; 3]]) -> Option<(Vec3, Vec3)> {
    scene::math::bounds3(points.iter().map(|&p| p.into()))
}

#[pyfunction(name = "getBoundingBox")]
fn get_bounding_box(n: usize) -> PyResult<Option<(V3, V3)>> {
    ctx(|c| {
        let root = node(c, n)?;
        let to_local = frame(c, Some(n))?.inverse();
        let mut corners = Vec::new();
        for &id in c.map.subtree(root) {
            let Some((lo, hi)) = mesh_of(c, id).and_then(|m| aabb(&m.positions)) else { continue };
            let m = to_local * c.map.world_matrix(id).unwrap_or(Mat4::IDENTITY);
            corners.extend(scene::math::box_corners(lo, hi).map(|p| m.transform_point3(p)));
        }
        let bounds = scene::math::bounds3(corners);
        Ok(bounds.map(|(a, b)| (v3(a), v3(b))))
    })
}

type Rows = [[f32; 4]; 4];

fn rows(m: Mat4) -> Rows {
    m.transpose().to_cols_array_2d()
}

fn from_rows(r: Rows) -> Mat4 {
    Mat4::from_cols_array_2d(&r).transpose()
}

fn transform_of(m: Mat4) -> PyResult<Transform> {
    if !m.is_finite() || m.determinant().abs() < 1e-12 {
        return Err(PyValueError::new_err("Matrix is not invertible"));
    }
    Ok(Transform::from_matrix(&m))
}

/// Setzt Weltmatrizen in einem Befehl.
fn place(map: &mut scene::MapDocument, matrices: impl IntoIterator<Item = (NodeId, Rows)>) -> PyResult<()> {
    let matrices: Vec<_> = matrices.into_iter().map(|(n, m)| (n, from_rows(m))).collect();
    matrices.iter().try_for_each(|&(_, m)| transform_of(m).map(|_| ()))?;
    map.set_world_matrices(matrices).map_err(err)
}

fn set_local(c: &mut Context<'_>, node: NodeId, m: Mat4) -> PyResult<()> {
    let transform = transform_of(m)?;
    c.map.execute(Command::SetTransform { node, transform }).map(|_| ()).map_err(err)
}

#[pyfunction(name = "getLocalMatrix")]
fn get_local_matrix(n: usize) -> PyResult<Rows> {
    ctx(|c| Ok(rows(c.map.local_transform(node(c, n)?).matrix())))
}

#[pyfunction(name = "getWorldMatrix")]
fn get_world_matrix(n: usize) -> PyResult<Rows> {
    ctx(|c| Ok(rows(frame(c, Some(n))?)))
}

#[pyfunction(name = "setLocalMatrix")]
fn set_local_matrix(n: usize, m: Rows) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        set_local(c, node, from_rows(m))
    })
}

#[pyfunction(name = "setWorldMatrix")]
fn set_world_matrix(n: usize, m: Rows) -> PyResult<()> {
    ctx(|c| {
        let node = node(c, n)?;
        place(c.map, [(node, m)])
    })
}

/// Weltmatrizen vieler Nodes in einem Befehl.
#[pyfunction(name = "setWorldMatrices")]
fn set_world_matrices(nodes: Vec<usize>, matrices: Vec<Rows>) -> PyResult<()> {
    ctx(|c| {
        if nodes.len() != matrices.len() {
            return Err(PyValueError::new_err("Number of nodes and matrices differs"));
        }
        let nodes = nodes.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?;
        place(c.map, nodes.into_iter().zip(matrices))
    })
}

// ------------------------------------------------------------------ Terrain

#[pyfunction(name = "hasTerrain")]
fn has_terrain() -> PyResult<bool> {
    ctx(|c| Ok(c.terrain_height.is_some() || c.map.shared_heightmap().is_some()))
}

#[pyfunction(name = "getTerrainHeight")]
fn get_terrain_height(x: f32, z: f32) -> PyResult<Option<f32>> {
    ctx(|c| match c.terrain_height {
        Some(h) => Ok(h(x, z)),
        None if c.map.shared_heightmap().is_some() => Ok(c.map.terrain_height_at(x, z)),
        None => Err(PyRuntimeError::new_err("no terrain loaded")),
    })
}

// ------------------------------------------------------------------ Bodentexturen

fn ground_textures(c: &Context<'_>) -> PyResult<(scene::TerrainLayers, Vec<scene::ground_textures::GroundTexture>)> {
    let l = c.map.terrain_layers().ok_or_else(|| PyRuntimeError::new_err("The map has no terrain"))?;
    let g = l.ground_textures();
    Ok((l, g))
}

fn added_name(c: &Context<'_>, added: &[usize]) -> String {
    c.map.terrain_layers().unwrap_or_default().ground_textures().into_iter().find(|g| g.layers.contains(&added[0])).map(|g| g.name).unwrap_or_default()
}

#[pyfunction(name = "getGroundTextures")]
fn get_ground_textures() -> PyResult<Vec<(String, Vec<String>, Option<u64>)>> {
    ctx(|c| {
        let (l, groups) = ground_textures(c)?;
        let usage = c.map.terrain_layer_usage();
        Ok(groups
            .into_iter()
            .map(|g| {
                let texels = usage.as_ref().map(|u| g.layers.iter().map(|&i| u.get(i).copied().unwrap_or(0)).sum());
                (g.name, g.layers.iter().map(|&i| l.layers[i].name.clone()).collect(), texels)
            })
            .collect())
    })
}

#[pyfunction(name = "addGroundTextureFromFile")]
fn add_ground_texture_from_file(path: String) -> PyResult<String> {
    ctx(|c| {
        check_read(std::path::Path::new(&path))?;
        let (paths, base) = (c.map.path_config().clone(), c.map.base_dir());
        let t = scene::ground_textures::template_from_diffuse(std::path::Path::new(&path), &|p| paths.to_i3d_filename(&base, p));
        let added = c.map.add_ground_texture(&t.to_new()).map_err(err)?;
        Ok(added_name(c, &added))
    })
}

#[pyfunction(name = "addGroundTextureFromBasegame")]
#[pyo3(signature = (name, map="mapUS"))]
fn add_ground_texture_from_basegame(name: String, map: &str) -> PyResult<String> {
    ctx(|c| {
        let catalog = scene::ground_textures::basegame_catalog(&c.map.path_config().data_dir);
        let t = catalog
            .iter()
            .find(|t| t.source.eq_ignore_ascii_case(map) && t.name.eq_ignore_ascii_case(&name))
            .ok_or_else(|| PyValueError::new_err(format!("Base game ground texture {name} not found in {map}")))?;
        let added = c.map.add_ground_texture(&t.to_new()).map_err(err)?;
        Ok(added_name(c, &added))
    })
}

#[pyfunction(name = "deleteGroundTexture")]
#[pyo3(signature = (name, replacement=None))]
fn delete_ground_texture(name: String, replacement: Option<String>) -> PyResult<u64> {
    ctx(|c| {
        let (_, groups) = ground_textures(c)?;
        let find = |n: &str| groups.iter().find(|g| g.name.eq_ignore_ascii_case(n)).ok_or_else(|| PyValueError::new_err(format!("Ground texture {n} not found")));
        let remove = find(&name)?.layers.clone();
        let target = match &replacement {
            Some(r) => find(r)?.layers.clone(),
            None => Vec::new(),
        };
        c.map.delete_ground_texture(&remove, &target).map_err(err)
    })
}

#[pyfunction(name = "setGroundTextureFile")]
#[pyo3(signature = (layer, slot, filename))]
fn set_ground_texture_file(layer: String, slot: String, filename: Option<String>) -> PyResult<()> {
    ctx(|c| {
        let (l, _) = ground_textures(c)?;
        let node = l.layers.iter().find(|x| x.name == layer).and_then(|x| x.node).ok_or_else(|| PyValueError::new_err(format!("Layer {layer} not found")))?;
        let attr = match slot.to_ascii_lowercase().as_str() {
            "diffuse" => "detailMapId",
            "normal" => "normalMapId",
            "height" => "heightMapId",
            "displacement" => "displacementMapId",
            _ => return Err(PyValueError::new_err("slot: diffuse, normal, height or displacement")),
        };
        c.map.execute(Command::SetFileRef { node, attr: attr.into(), filename }).map(|_| ()).map_err(err)
    })
}

// ------------------------------------------------------------------ Foliage

#[pyfunction(name = "getFoliageLayers")]
fn get_foliage_layers() -> PyResult<Vec<(String, u32, u32, usize, Vec<String>)>> {
    ctx(|c| {
        let fs = c.map.foliage_system().unwrap_or_default();
        Ok(fs
            .multi_layers
            .iter()
            .map(|m| {
                let f = m.file_id.and_then(|id| c.map.file(id)).map(|f| f.filename.clone()).unwrap_or_default();
                (f, m.num_type_index_channels, m.state_channels(), m.max_types(), m.types.iter().map(|t| t.name.clone()).collect())
            })
            .collect())
    })
}

#[pyfunction(name = "addFoliageType")]
#[pyo3(signature = (name, xml, layer=None, size=2048, type_channels=0))]
fn add_foliage_type(name: String, xml: String, layer: Option<usize>, size: usize, type_channels: u32) -> PyResult<(usize, u32)> {
    ctx(|c| {
        let path = c.map.resolve_path(&xml);
        let t = scene::foliage_edit::read_foliage_template(&path, xml.clone())
            .ok_or_else(|| PyValueError::new_err(format!("{xml}: no foliage XML (<foliageType>) found")))?;
        let target = match layer {
            Some(i) => scene::foliage_edit::FoliageTarget::Layer(i),
            None => scene::foliage_edit::FoliageTarget::New { size, type_index_channels: type_channels },
        };
        c.map.add_foliage_type(&target, &name, &xml, t.state_channels).map_err(err)
    })
}

#[pyfunction(name = "removeFoliageType")]
fn remove_foliage_type(name: String) -> PyResult<()> {
    ctx(|c| {
        let fs = c.map.foliage_system().unwrap_or_default();
        let (i, t) = fs
            .multi_layers
            .iter()
            .enumerate()
            .find_map(|(i, m)| m.types.iter().position(|t| t.name.eq_ignore_ascii_case(&name)).map(|k| (i, k as u32 + 1)))
            .ok_or_else(|| PyValueError::new_err(format!("FoliageType {name} not found")))?;
        c.map.remove_foliage_type(i, t).map_err(err)
    })
}

#[pyfunction(name = "setFoliageChannels")]
fn set_foliage_channels(layer: usize, type_channels: u32, state_channels: u32) -> PyResult<()> {
    ctx(|c| c.map.set_foliage_channels(layer, type_channels, state_channels).map_err(err))
}

// ------------------------------------------------------------------ Straßen (Road Toolkit)

/// Rust-Einstellungen als Python-Objekt.
fn to_py<T: serde::Serialize>(py: Python<'_>, v: &T) -> PyResult<Py<PyAny>> {
    let text = serde_json::to_string(v).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
    Ok(py.import("json")?.call_method1("loads", (text,))?.unbind())
}

/// Python-Wert (dict, Liste, Zahl, Text …) als JSON.
fn from_py(v: &Bound<'_, PyAny>) -> PyResult<serde_json::Value> {
    let text: String = v.py().import("json")?.call_method1("dumps", (v,))?.extract()?;
    serde_json::from_str(&text).map_err(|e| PyValueError::new_err(format!("Invalid value: {e}")))
}

/// `base` mit den Einträgen aus dem Python-dict `changes` überschrieben (verschachtelt).
fn merged<T: serde::Serialize + serde::de::DeserializeOwned>(base: &T, changes: Option<&Bound<'_, PyAny>>) -> PyResult<T> {
    fn merge(a: &mut serde_json::Value, b: serde_json::Value) {
        match (a, b) {
            (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
                for (k, v) in b {
                    merge(a.entry(k).or_insert(serde_json::Value::Null), v);
                }
            }
            (a, b) => *a = b,
        }
    }
    let invalid = |e: serde_json::Error| PyValueError::new_err(format!("Settings: {e}"));
    let mut value = serde_json::to_value(base).map_err(invalid)?;
    if let Some(c) = changes {
        merge(&mut value, from_py(c)?);
    }
    serde_json::from_value(value).map_err(invalid)
}

fn road_settings(c: &Context<'_>, n: usize) -> PyResult<(NodeId, scene::roads::Road)> {
    let id = node(c, n)?;
    let road = c.map.road(id).ok_or_else(|| PyValueError::new_err(format!("{n} is not a road spline")))?;
    Ok((id, road))
}

#[pyfunction(name = "getRoads")]
fn get_roads() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.roads().iter().map(|r| r.node.index()).collect()))
}

#[pyfunction(name = "getPendingRoads")]
fn get_pending_roads() -> PyResult<Vec<usize>> {
    ctx(|c| Ok(c.map.road_overview().pending.iter().map(|n| n.index()).collect()))
}

#[pyfunction(name = "createRoad")]
#[pyo3(signature = (points, kind="Main", lanes=2, settings=None))]
fn create_road(points: Vec<V3>, kind: &str, lanes: u8, settings: Option<Bound<'_, PyAny>>) -> PyResult<usize> {
    ctx(|c| {
        let kind = match kind {
            "Main" => scene::roads::RoadKind::Main,
            "Side" => scene::roads::RoadKind::Side,
            "Track" => scene::roads::RoadKind::Track,
            _ => return Err(PyValueError::new_err("kind: Main, Side or Track")),
        };
        let road = merged(&scene::roads::Road::preset(kind, lanes), settings.as_ref())?;
        let points: Vec<Vec3> = points.into_iter().map(Vec3::from).collect();
        c.map.create_road(&points, &road).map(|n| n.index()).map_err(err)
    })
}

#[pyfunction(name = "getRoadSettings")]
fn get_road_settings(py: Python<'_>, n: usize) -> PyResult<Py<PyAny>> {
    ctx(|c| to_py(py, &road_settings(c, n)?.1))
}

#[pyfunction(name = "setRoadSettings")]
fn set_road_settings(n: usize, settings: Bound<'_, PyAny>) -> PyResult<()> {
    ctx(|c| {
        let (id, road) = road_settings(c, n)?;
        let new = scene::roads::Road { id: road.id, ..merged(&road, Some(&settings))? };
        c.map.set_road(id, &new).map_err(err)
    })
}

#[pyfunction(name = "getRoadNetwork")]
fn get_road_network(py: Python<'_>) -> PyResult<Py<PyAny>> {
    ctx(|c| to_py(py, &c.map.road_network()))
}

#[pyfunction(name = "setRoadNetwork")]
fn set_road_network(settings: Bound<'_, PyAny>) -> PyResult<()> {
    ctx(|c| {
        let new = merged(&c.map.road_network(), Some(&settings))?;
        c.map.set_road_network(&new).map_err(err)
    })
}

#[pyfunction(name = "getRoadJunctions")]
fn get_road_junctions() -> PyResult<Vec<(String, (f32, f32), Vec<(usize, bool)>)>> {
    ctx(|c| {
        let roads = c.map.roads();
        let arms = |j: &scene::roads::JunctionInfo| j.arms.iter().map(|a| (roads[a.road].node.index(), a.out > 0.0)).collect();
        Ok(c.map.road_junctions().iter().map(|j| (english(j.label()), (j.pos.x, j.pos.y), arms(j))).collect())
    })
}

#[pyfunction(name = "generateRoads")]
#[pyo3(signature = (nodes=None, ground=true))]
fn generate_roads(nodes: Option<Vec<usize>>, ground: bool) -> PyResult<(usize, usize, usize)> {
    ctx(|c| {
        let nodes = nodes.map(|n| n.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()).transpose()?;
        let r = c.map.generate_roads(nodes.as_deref(), ground).map_err(err)?;
        Ok((r.roads, r.junctions, r.traffic))
    })
}

#[pyfunction(name = "deleteRoad")]
fn delete_road(n: usize) -> PyResult<()> {
    ctx(|c| {
        let (id, _) = road_settings(c, n)?;
        c.map.delete_road(id).map_err(err)
    })
}

// ------------------------------------------------------------------ Assets

#[pyfunction(name = "getAssets")]
#[pyo3(signature = (search="", folder=None))]
fn get_assets(search: &str, folder: Option<std::path::PathBuf>) -> PyResult<Vec<(String, String, String, String)>> {
    ctx(|c| {
        let paths = c.map.path_config();
        let list = match folder {
            Some(dir) => {
                check_read(&dir)?;
                std::sync::Arc::new(scene::asset_catalog::folder(&dir, paths, c.map.path()))
            }
            None => scene::asset_catalog::basegame(paths),
        };
        Ok(list.iter().filter(|a| a.matches(search)).map(|a| (a.name.clone(), a.category.clone(), a.group.clone(), a.id())).collect())
    })
}

#[pyfunction(name = "insertAsset")]
#[pyo3(signature = (path, x, y, z, reference=true))]
fn insert_asset(path: &str, x: f32, y: f32, z: f32, reference: bool) -> PyResult<Vec<usize>> {
    ctx(|c| {
        // `datei.i3d#1|0`: einzelner Node einer Sammeldatei
        let (file, node) = match path.rsplit_once('#') {
            Some((file, node)) if file.to_lowercase().ends_with(".i3d") => (file, Some(node)),
            _ => (path, None),
        };
        let file = c.map.resolve_path(file);
        check_read(&file)?;
        let nodes = c.map.insert_asset(&file, node, reference, Vec3::new(x, y, z)).map_err(err)?;
        Ok(nodes.iter().map(|n| n.index()).collect())
    })
}

/// glTF/GLB, FBX oder OBJ importieren; `position=None`: Koordinaten der Datei, sonst steht das Modell auf dem Punkt.
#[pyfunction(name = "importModel")]
#[pyo3(signature = (path, position=None, scale=1.0, zUp=false, textures=true, maxTexture=4096, directXNormals=false, lights=false, cameras=false))]
#[allow(non_snake_case, clippy::too_many_arguments)]
fn import_model(py: Python<'_>, path: &str, position: Option<V3>, scale: f32, zUp: bool, textures: bool, maxTexture: u32, directXNormals: bool, lights: bool, cameras: bool) -> PyResult<Vec<usize>> {
    if textures {
        crate::sandbox::desktop_only("Writing imported textures (use textures=False)")?;
    }
    let (nodes, warnings) = ctx(|c| {
        let fail = |e: model_import::ImportError| err(SceneError::Invalid(e.to_string()));
        let options = model_import::Options { scale, z_up: zUp, textures, max_texture: maxTexture, directx_normals: directXNormals, lights, cameras };
        let file = c.map.resolve_path(path);
        check_read(&file)?;
        let model = model_import::read(&file).map_err(fail)?;
        let prepared = model_import::prepare(&model, &options, &model_import::Target::of(c.map)).map_err(fail)?;
        let placement = position.map_or(model_import::Placement::File, |(x, y, z)| model_import::Placement::At(Vec3::new(x, y, z)));
        let made = model_import::insert(c.map, prepared, placement).map_err(fail)?;
        Ok((made.roots.iter().map(|n| n.index()).collect(), made.warnings))
    })?;
    for w in warnings {
        py.import("builtins")?.call_method1("print", (w,))?;
    }
    Ok(nodes)
}

#[pyfunction(name = "saveAsset")]
#[pyo3(signature = (path, nodes=None))]
fn save_asset(path: &str, nodes: Option<Vec<usize>>) -> PyResult<String> {
    ctx(|c| {
        let nodes = match nodes {
            Some(list) => list.into_iter().map(|n| node(c, n)).collect::<PyResult<Vec<_>>>()?,
            None => c.map.selection.nodes().to_vec(),
        };
        let file = c.map.resolve_path(path);
        check_write(&file)?;
        let saved = c.map.save_asset(&nodes, &file).map_err(err)?;
        Ok(saved.to_string_lossy().replace('\\', "/"))
    })
}

#[pyfunction(name = "createMod")]
#[pyo3(signature = (path, folder, name=None, title="", author="", textures=true))]
fn create_mod(path: &str, folder: std::path::PathBuf, name: Option<String>, title: &str, author: &str, textures: bool) -> PyResult<String> {
    ctx(|c| {
        check_write(&folder)?;
        let paths = c.map.path_config();
        let mut xml = c.map.resolve_path(path);
        check_read(&xml)?;
        if path.to_lowercase().ends_with(".i3d") {
            let list = scene::asset_catalog::basegame(paths);
            let asset = list.iter().find(|a| a.kind.is_some() && scene::paths::same_file(&a.file, &xml));
            xml = asset.and_then(|a| a.xml.clone()).ok_or_else(|| err(SceneError::Invalid(format!("Not a vehicle or building of the base game: {path}"))))?;
        }
        let name = name.unwrap_or_else(|| scene::new_mod::suggested_name(&xml));
        let spec = scene::new_mod::NewMod { xml, folder, name, title: title.into(), author: author.into(), textures };
        let made = scene::new_mod::create(&spec, paths).map_err(err)?;
        Ok(made.scene.to_string_lossy().replace('\\', "/"))
    })
}

/// Hilfsmodul `betterGE_tools` der mitgelieferten Skripte (`tools.py`).
fn register_tools(py: Python<'_>) -> PyResult<()> {
    let m = PyModule::new(py, "betterGE_tools")?;
    let builtins = py.import("builtins")?;
    let code = builtins.call_method1("compile", (include_str!("tools.py"), "<betterGE_tools>", "exec"))?;
    builtins.call_method1("exec", (code, m.dict()))?;
    py.import("sys")?.getattr("modules")?.set_item("betterGE_tools", m)
}

/// Registriert `betterGE` und den bisherigen Importnamen `bettereditor` im Interpreter.
pub(crate) fn register(py: Python<'_>) -> PyResult<()> {
    crate::sandbox::install(py)?;
    let modules = py.import("sys")?.getattr("modules")?;
    if modules.contains("betterGE")? {
        return Ok(());
    }
    let m = PyModule::new(py, "betterGE")?;
    macro_rules! add {
        ($($f:ident),* $(,)?) => { $(
            let function = wrap_pyfunction!($f, &m)?;
            m.add(stringify!($f), &function)?;
            m.add_function(function)?;
        )* };
    }
    add!(
        get_assets,
        insert_asset,
        import_model,
        save_asset,
        create_mod,
        get_roads,
        get_pending_roads,
        create_road,
        get_road_settings,
        set_road_settings,
        get_road_network,
        set_road_network,
        get_road_junctions,
        generate_roads,
        delete_road,
        get_selection,
        set_selection,
        sort_by_hierarchy,
        get_root_nodes,
        get_children,
        get_parent,
        get_stable_id,
        resolve_id,
        find_by_name,
        get_name,
        set_name,
        get_type,
        get_attribute,
        set_attribute,
        get_material_slot_name,
        set_material_slot_name,
        get_translation,
        set_translation,
        get_rotation,
        set_rotation,
        get_scale,
        set_scale,
        get_world_translation,
        get_world_rotation,
        world_to_local,
        local_to_world,
        world_direction_to_local,
        local_direction_to_world,
        has_terrain,
        get_terrain_height,
        get_ground_textures,
        add_ground_texture_from_file,
        add_ground_texture_from_basegame,
        delete_ground_texture,
        set_ground_texture_file,
        get_foliage_layers,
        add_foliage_type,
        remove_foliage_type,
        set_foliage_channels,
        is_node,
        get_index_path,
        duplicate,
        duplicate_to,
        duplicate_many_to,
        delete,
        create_transform_group,
        set_parent,
        get_visibility,
        set_visibility,
        get_clip_distance,
        set_clip_distance,
        get_combined_clip_distance,
        get_shape_type,
        get_bounding_sphere,
        get_bounding_box,
        get_local_matrix,
        get_world_matrix,
        set_local_matrix,
        set_world_matrix,
        set_world_matrices,
    );
    animation::register(&m)?;
    environment::register(&m)?;
    objects::register(&m)?;
    splines::register(&m)?;
    terrain::register(&m)?;
    materials::register(&m)?;
    mod_data::register(&m)?;
    meshes::register(&m)?;
    navmeshes::register(&m)?;
    areas::register(&m)?;
    procedural::register(&m)?;
    fields::register(&m)?;
    checks::register(&m)?;
    placeables::register(&m)?;
    buildings::register(&m)?;
    icons::register(&m)?;
    crate::ui::register(py, &m)?;
    modules.set_item("bettereditor", &m)?;
    modules.set_item("betterGE", m)?;
    register_tools(py)?;
    Ok(())
}
