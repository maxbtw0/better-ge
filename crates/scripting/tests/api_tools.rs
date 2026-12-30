//! Python-API für Gelände, Data Planes, Splines, Eigenschaften und Materialien. Jeder Test prüft auch, dass ein
//! Skriptlauf mit einem Undo vollständig zurückgeht.

use std::path::PathBuf;

use scene::{MapDocument, OpenOptions, PathConfig};
use scripting::{run, Context, Script};
use terrain::{Gdm, GdmHeader, Grid, Grle};

const TERRAIN: &str = r#"<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/><File fileId="2" filename="data/infoLayer_farmlands.png"/>
    <File fileId="5" filename="data/densityMap_fruits.png"/><File fileId="10" filename="data/grass_weight.png"/>
    <File fileId="11" filename="data/sand01_weight.png"/><File fileId="12" filename="data/sand02_weight.png"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <Layer name="grass" weightMapId="10"/><Layer name="sand01" weightMapId="11"/><Layer name="sand02" weightMapId="12"/>
        <CombinedLayer name="SAND" layers="sand01;sand02"/>
        <InfoLayer name="farmlands" fileId="2" numChannels="8"><Group name="Low" firstChannel="0" numChannels="3"><Option value="1" name="Eins"/></Group></InfoLayer>
        <FoliageSystem cellSize="8">
          <FoliageMultiLayer densityMapId="5" numChannels="6" numTypeIndexChannels="2"><FoliageType name="wheat"/><FoliageType name="oat"/></FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
  </Scene>
</i3D>"#;

fn terrain_map(name: &str) -> (PathBuf, MapDocument) {
    let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), TERRAIN).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::new(65, 65)).unwrap();
    std::fs::write(dir.join("data/infoLayer_farmlands.grle"), Grle::new(256, 256).encode().unwrap()).unwrap();
    std::fs::write(dir.join("data/densityMap_fruits.gdm"), Gdm::new(GdmHeader::new_fs25(256, 6, vec![], 0).unwrap()).encode()).unwrap();
    let opts = OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false };
    let mut map = MapDocument::open_with(dir.join("t.i3d"), opts).unwrap();
    let weights = [Some(Grid::filled(64, 64, 255u8)), Some(Grid::new(64, 64)), Some(Grid::new(64, 64))];
    map.attach_terrain_weights(terrain::weights::pack_weights(&weights).unwrap());
    (dir, map)
}

fn doc() -> MapDocument {
    let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Scene><TransformGroup name="group" translation="100 0 0" rotation="0 90 0" nodeId="1"/></Scene></i3D>"#;
    MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default())
}

/// Führt `src` nach den Hilfsfunktionen aus.
fn exec(map: &mut MapDocument, src: &str) {
    const HELPERS: &str = "import betterGE as ge
def near(a, b, eps=1e-3):
    a, b = (a, b) if hasattr(a, '__len__') else ([a], [b])
    return len(a) == len(b) and all(abs(x - y) <= eps for x, y in zip(a, b))
def fails(f, *args, **kw):
    try:
        f(*args, **kw)
    except ValueError:
        return True
    return False
";
    let script = Script::from_source(format!("{HELPERS}{src}"), "test", None);
    run(&script, Context { map, terrain_height: None }).unwrap_or_else(|e| panic!("{}", e.message));
}

#[test]
fn stable_ids_follow_edits_and_reject_other_documents() {
    let mut map = doc();
    assert!(doc().resolve_id(&map.stable_id(map.nodes()[0])).is_none());
    exec(&mut map, r#"
n = ge.findByName("group")
key = ge.getStableId(n)
p = ge.createTransformGroup("parent")
ge.setParent(n, p)
assert ge.resolveId(key) == n
assert ge.getStableId(ge.duplicate(n)) != key
ge.delete(n)
assert ge.resolveId(key) is None
"#);
}

#[test]
fn terrain_is_sculpted_painted_and_undone_in_one_step() {
    let (dir, mut map) = terrain_map("scripting-terrain");
    exec(
        &mut map,
        "info = ge.getTerrainInfo()
assert (info['size'], info['width'], info['origin']) == (64, 65, [0, 0, 0]), info
assert ge.sculptTerrain([(0, 0)], 10, amount=5) > 100
assert near(ge.getTerrainHeights(32, 32, 1, 1)[0], [5], 0.02), ge.getTerrainHeights(32, 32, 1, 1)
ge.sculptTerrain([(0, 0)], 10, 'lower', amount=2)
assert near(ge.getTerrainHeights(32, 32, 1, 1)[0], [3], 0.02)
ge.sculptTerrain([(-20, 0), (20, 0)], 3, 'flatten', height=8, hardness=1, connect=True)
assert all(near(h, 8, 0.01) for h in ge.getTerrainHeights(12, 32, 41, 1)[0])
ge.sculptTerrain([(0, 0)], 6, 'smooth')
ge.sculptTerrain([(0, 0)], 6, 'erode', seed=3)
assert ge.setTerrainHeights(0, 0, [[1, 2], [3, 4]]) == 4
assert near(ge.getTerrainHeights(0, 0, 2, 2)[1], [3, 4], 0.01)
assert ge.getTerrainSlope(-31.5, -31.5) > 30 and ge.getTerrainSlope(25, 25) == 0

assert ge.paintGroundTexture('SAND', [(0, 5, 0)], 5) > 60
assert ge.getGroundTextureAt(0, 0) in ('sand01', 'sand02') and ge.getGroundTextureAt(20, 20) == 'grass'
assert ge.fillGroundTexture('grass', [(-30, -30), (30, -30), (30, 30), (-30, 30)], onTexture='SAND') > 60
assert ge.getGroundTextureAt(0, 0) == 'grass'
assert ge.paintGroundTexture('sand01', [(20, 20)], 4, slope=(10, 90)) == 0

assert ge.paintFoliage('oat', [(10, 10)], 3, state=4) > 300
assert ge.getFoliageAt(10, 10) == [('oat', 4)]
assert ge.paintFoliage('wheat', [(10, 10)], 3, remove=True) == 0, 'entfernt nur Weizen'
assert ge.fillFoliage('wheat', [(8, 8), (12, 8), (12, 12), (8, 12)], onFoliage='oat') > 200
assert ge.getFoliageAt(10, 10) == [('wheat', 1)] and ge.getFoliageAt(0, 0) == []

plane = [p for p in ge.getDataPlanes() if p['kind'] == 'info'][0]
assert plane['name'] == 'farmlands' and plane['groups'][0]['options'] == [[1, 'Eins']], plane
assert ge.getDataPlaneSize('farmlands') == (256, 256)
assert ge.paintDataPlane('farmlands', 200, [(0, 0)], 2) > 150
assert ge.getDataPlaneValue(plane['id'], 0, 0) == 200 and ge.getDataPlaneValue('farmlands', 0, 0, 'Low') == 200 % 8
assert ge.setDataPlaneValue('farmlands', 0, 0, 1, group='Low') and ge.getDataPlaneValue('farmlands', 0, 0) == 201
assert not ge.setDataPlaneValue('farmlands', 500, 0, 1)
assert ge.fillDataPlane('farmlands', 9, [(20, 20), (24, 20), (24, 24), (20, 24)]) >= 256
assert ge.fillDataPlane('farmlands', 8, [(20, 20), (24, 20), (24, 24), (20, 24)], remove=True) == 0
assert ge.setDataPlanePixels('farmlands', 1, 2, [[1, 2, 3], [4, 5, 6]]) == 6
assert ge.getDataPlanePixels('farmlands', 0, 2, 4, 2) == [[0, 1, 2, 3], [0, 4, 5, 6]]

square = [(0, 0), (1, 0), (1, 1)]
assert fails(ge.paintGroundTexture, 'gibtsnicht', [(0, 0)], 1) and fails(ge.paintFoliage, 'oat', [(0, 0)], 1, state=16)
assert fails(ge.fillDataPlane, 'farmlands', 256, square) and fails(ge.fillDataPlane, 'farmlands', 1, square[:2])
assert fails(ge.getDataPlanePixels, 'farmlands', 250, 0, 7, 1) and fails(ge.setTerrainHeights, 64, 64, [[1, 2]])
assert fails(ge.sculptTerrain, [(0, 0)], 0) and fails(ge.sculptTerrain, [(0,)], 1) and fails(ge.sculptTerrain, [(0, 0)], 1, 'flatten')
",
    );
    let fruits = map.plane(5).unwrap().get(168, 168);
    assert_ne!(fruits, 0);
    assert!(map.undo() && !map.can_undo(), "ein Skriptlauf = ein Schritt");
    assert!(map.heightmap().unwrap().data.iter().all(|&v| v == 0));
    for id in [2, 5] {
        let p = map.plane(id).unwrap();
        assert!((0..256).all(|y| (0..256).all(|x| p.get(x, y) == 0)), "Plane {id}");
    }
    assert_eq!(map.texture_layer_at(0.0, 0.0), Some(0));
    assert!(map.redo());
    assert_eq!(map.plane(5).unwrap().get(168, 168), fruits);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_exception_restores_the_terrain() {
    let (dir, mut map) = terrain_map("scripting-terrain-error");
    let script = Script::from_source("import betterGE as ge\nge.sculptTerrain([(0, 0)], 10)\nge.paintDataPlane('farmlands', 3, [(0, 0)], 5)\nraise Exception('x')".into(), "test", None);
    assert!(run(&script, Context { map: &mut map, terrain_height: None }).is_err());
    assert!(map.heightmap().unwrap().data.iter().all(|&v| v == 0));
    assert_eq!(map.plane_value_at(2, 0.0, 0.0).unwrap(), Some(0));
    assert!(!map.can_undo());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn procedural_placement_with_and_without_masks() {
    let (dir, mut map) = terrain_map("scripting-procedural");
    std::fs::write(dir.join("baum.i3d"), "<i3D><Scene><TransformGroup name=\"b\" nodeId=\"1\"/></Scene></i3D>").unwrap();
    let script = "import betterGE as ge
rule = ge.getPlacementRule()
ge.scatterInMask(rule['preset'], rule['mask'])
group = ge.findByName(rule['target'])
for x, z in ge.getPlacementMaskPoints(rule['mask'], 3):
    assert ge.getPlacementMaskAt(rule['mask'], x, z) > 0
    n = ge.createTransformGroup('stein', group)
    ge.setTranslation(n, x, 0, z)
print('fertig')
";
    std::fs::write(dir.join("scatter.py"), script).unwrap();
    std::fs::write(dir.join("kaputt.py"), "raise Exception('absichtlich')").unwrap();
    exec(
        &mut map,
        "items = [{'file': 'baum.i3d', 'spacing': 4, 'scale': (0.9, 1.1)}, {'foliage': 'wheat', 'state': 3, 'percent': 3}, {'foliage': 'oat', 'percent': 1}, {'texture': 'SAND'}]
r = ge.placeProcedural(items, [(0, 0)], 20)
assert r['trees'] > 20 and r['foliage'] > 1000 and r['textures'] > 500 and r['skipped'] == [], r
assert ge.placeProcedural(items, [(0, 0)], 20)['trees'] == 0
g = ge.findByName('procGenGroup')
assert len(ge.getChildren(g)) == r['trees'] and ge.getFoliageAt(0, 0)[0][0] in ('wheat', 'oat')
assert ge.placeProcedural(items, [(0, 0)], 25, remove=True)['removedTrees'] == r['trees'] and ge.getFoliageAt(0, 0) == []
n = ge.placeTreesAt(items, [(x, 5) for x in range(-20, 21, 4)], target='Reihe')
row = ge.getChildren(ge.findByName('Reihe'))
assert n == len(row) == 11 and sorted(round(ge.getWorldTranslation(t)[0]) for t in row) == list(range(-20, 21, 4))
ge.createPlacementMask('Wald')
assert ge.getPlacementMasks() == ['Wald'] and ge.paintPlacementMask('Wald', [(-10, 0), (10, 0)], 5, connect=True) > 200
assert ge.createPlacementRule('Wald', {'name': 'Mix', 'items': items, 'density': {'foliage': 50}, 'slope': (0, 30)}) == 0
rule = ge.getPlacementRules()[0]
assert rule['mask'] == 'Wald' and rule['enabled'] and near(rule['preset']['density']['foliage'], 50), rule
assert sorted(round(i['percent']) for i in rule['preset']['items']) == [25, 75, 100, 100], rule
a = ge.runPlacementRules()
b = ge.runPlacementRules()
assert a['trees'] > 3 and b['trees'] == b['removedTrees'] == a['trees'], (a, b)
ge.setPlacementRule(0, enabled=False)
assert ge.runPlacementRules()['trees'] == 0
assert fails(ge.placeProcedural, [], [(0, 0)], 5) and fails(ge.placeProcedural, [{'percent': 3}], [(0, 0)], 5) and fails(ge.createPlacementRule, 'nix', items)
# eigenes Skript als Regel: bekommt Maske und Zusammenstellung
ge.setPlacementRule(0, enabled=True, python='scatter.py')
assert ge.getPlacementRules()[0]['python'] == 'scatter.py'
c = ge.runPlacementRules()
names = [ge.getName(n) for n in ge.getChildren(g)]
assert c['trees'] == b['trees'] + names.count('stein') and names.count('stein') > 10, (b, c)
assert ge.runPlacementRules()['trees'] == c['trees'] and len(ge.getChildren(g)) == len(names)
assert ge.createPlacementRule('Wald', python='kaputt.py') == 1
try:
    ge.runPlacementRules()
    assert False
except RuntimeError as e:
    assert 'kaputt' in str(e) and 'absichtlich' in str(e), e
ge.deletePlacementRule(1)
ge.setPlacementRule(0, python='')
assert ge.getPlacementRules()[0]['python'] is None
ge.deletePlacementMask('Wald')
assert ge.getPlacementRules() == []",
    );
    assert!(map.undo() && !map.can_undo(), "ein Undo-Schritt");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn spline_surfaces_and_height_manipulators() {
    let xml = r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes/><Scene><TransformGroup name="group" translation="100 0 0" rotation="0 90 0" nodeId="1"/></Scene></i3D>"#;
    let mut map = MapDocument::from_document(i3dxml::Document::from_bytes(xml.as_bytes()).unwrap(), None, PathConfig::default());
    let png = std::env::temp_dir().join(format!("betterge_api_height_{}.png", std::process::id()));
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08\x10\0\0\0\0").unwrap();
    let src = format!(
        "png = {:?}
group = ge.findByName('group')
s = ge.createObject('splineSurface', 'dach', group, (10, 5, 20))
assert ge.getShapeType(s) == 'mesh' and ge.getParent(s) == group
u, v, p = ge.getSplineSurface(s)
assert (u, v) == (3, 3) and near(p[0], (10, 5, 20))
p = [(x, 5 + x * z, z) for z in range(4) for x in range(5)]
ge.setSplineSurface(s, 5, 4, p)
u, v, q = ge.getSplineSurface(s)
assert (u, v) == (5, 4) and all(near(a, b) for a, b in zip(p, q))
assert fails(ge.setSplineSurface, s, 2, 4, p[:8]) and fails(ge.setSplineSurface, s, 5, 4, p[1:]) and fails(ge.getSplineSurface, group)
h = ge.createHeightManipulator(png, 'hügel', group, (1, 2, 3))
assert ge.getName(h) == 'hügel' and near(ge.getWorldTranslation(h), (1, 2, 3)) and ge.getSelected() == []
assert ge.getAttribute(h, 'type') == '0' and ge.getProperty(h, 'noiseOctave') == 8
ge.setHeightManipulatorFile(h, png)
assert fails(ge.createHeightManipulator, 'gibtsnicht.png') and fails(ge.setHeightManipulatorFile, group, png)
",
        png.to_string_lossy().replace('\\', "/")
    );
    exec(&mut map, &src);
    let _ = std::fs::remove_file(&png);
}

#[test]
fn splines_are_created_edited_and_evaluated_in_world_space() {
    let mut map = doc();
    exec(
        &mut map,
        "group = ge.findByName('group')
points = [(0, 0, 0), (10, 1, 5), (25, 0, 0), (40, 2, -5)]
ge.setSelection([group])
s = ge.createSpline(points, 'weg', group)
assert ge.getSelected() == [group] and ge.getParent(s) == group and ge.getName(s) == 'weg' and ge.getShapeType(s) == 'spline'
assert all(near(a, b) for a, b in zip(ge.getSplinePoints(s), points)), ge.getSplinePoints(s)
assert near(ge.getWorldTranslation(s), points[0])
assert not near(ge.getSplinePoints(s, False)[1], points[1])
length = ge.getSplineLength(s)
assert 41 < length < 46, length
assert near(ge.getSplinePosition(s, 0), points[0]) and near(ge.getSplinePosition(s, 999), points[-1])
x, y, z = ge.getSplineDirection(s, 5)
assert near(x * x + y * y + z * z, 1) and x > 0.5
samples = ge.sampleSpline(s, 10)
assert len(samples) == 5 and near(samples[2][0], ge.getSplinePosition(s, 20))
distance, position = ge.getNearestSplinePoint(s, *points[1])
assert near(position, points[1], 0.01) and near(ge.getSplinePosition(s, distance), position, 0.01)
ge.moveSplinePoint(s, 1, 10, 1, 8)
moved = ge.getSplinePoints(s)
assert near(moved[1], (10, 1, 8)) and near(moved[2], points[2])
ge.setSplineClosed(s, True)
assert ge.isSplineClosed(s) and all(near(a, b) for a, b in zip(ge.getSplinePoints(s), moved))
assert ge.getSplineLength(s) > 80 and near(ge.getSplinePosition(s, ge.getSplineLength(s) + 3), ge.getSplinePosition(s, 3), 0.01)
ge.setSplineLinear(s, True)
assert ge.isSplineLinear(s) and all(near(a, b) for a, b in zip(ge.getSplinePoints(s), moved))
ge.setSplinePoints(s, [(0, 0, 0), (10, 0, 0), (10, 0, 10)])
assert near(ge.getSplineLength(s), 20 + 200 ** 0.5) and len(ge.sampleSpline(s, 10)) == 4
ge.setSplineClosed(s, False)
assert near(ge.getSplineLength(s), 20) and len(ge.sampleSpline(s, 10)) == 3
assert fails(ge.getSplineLength, group) and fails(ge.createSpline, [(0, 0, 0)]) and fails(ge.sampleSpline, s, 0)
assert fails(ge.createSpline, points[:2], closed=True) and fails(ge.moveSplinePoint, s, 3, 0, 0, 0)
ge.setSelection([])
",
    );
    let s = map.find_nodes(|n| map.spline(n).is_some())[0];
    let points = map.spline(s).unwrap().points.clone();
    assert!(map.undo() && !map.can_undo());
    assert!(map.find_by_name("weg").is_none());
    assert!(map.redo());
    let again = map.find_by_name("weg").unwrap();
    assert_eq!(map.spline(again).unwrap().points, points);
}

#[test]
fn areas_check_their_options_and_leave_no_overlap() {
    let (dir, mut map) = terrain_map("scripting-areas");
    exec(
        &mut map,
        "s = ge.createSpline([(-20, 5, 0), (20, 5, 0)], linear=True)
assert near([p[0] for p, _ in ge.sampleSplineAt(s, [0, 12.5, 99])], [-20, -7.5, 20]) and ge.getSplinePointDistances(s) == [0, 40]
points, closed = ge.getParallelSplinePoints(s, -2)[0]
assert not closed and all(near(a, b) for a, b in zip(points, [(-20, 5, -2), (20, 5, -2)])), points
assert ge.shapeTerrainAlongSpline(s, 4, limit='lower') == 0 and ge.shapeTerrainAlongSpline([s], 4, 2) > 200
# Aneinandergrenzende Anteile: jedes Pixel genau einmal
band = dict(splines=s, outer=5, patch=1.5, seed=9)
n = ge.paintDataPlaneArea('farmlands', 1, share=(0, 0.3), **band)
assert n + ge.paintDataPlaneArea('farmlands', 2, share=(0.3, 1), **band) == 160 * 40, n
assert ge.paintDataPlaneArea('farmlands', 4, onPlane=[('farmlands', None, 1)]) == n
assert ge.paintDataPlaneArea('farmlands', 9, notOnPlane=[('farmlands', None, None)]) == 256 * 256 - 160 * 40
assert ge.paintDataPlaneArea('farmlands', 9, remove=True, side='left', splines=s, inner=5, outer=6) == 160 * 4
for bad in (dict(outer=0), dict(outer=3, side='oben'), dict(outer=3, breite=1), dict(outer=3, share=(1, 0)), dict(outer=3, onPlane=[('farmlands', 'Low', None)])):
    assert fails(ge.paintDataPlaneArea, 'farmlands', 1, splines=s, **bad), bad
assert fails(ge.shapeTerrainAlongSpline, s, -1) and fails(ge.shapeTerrainAlongSpline, s, 4, limit='x') and fails(ge.getParallelSplinePoints, s, 1, 0)
f = ge.createField([(0, 0), (10, 0), (10, 10), (0, 10)], 'field77')
assert ge.getFields() == [f] and ge.getName(f) == 'field77' and near(ge.getFieldPoints(f)[2], (10, 0, 10)) and fails(ge.getFieldPoints, s)
assert ge.getMapPath().endswith('/t.i3d') and ge.resolvePath('data/dem.png') == ge.getMapPath()[:-5] + 'data/dem.png'
",
    );
    assert!(map.undo() && !map.can_undo());
    assert!(map.heightmap().unwrap().data.iter().all(|&v| v == 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn objects_have_typed_properties_physics_and_user_attributes() {
    let mut map = doc();
    exec(
        &mut map,
        "group = ge.findByName('group')
lamp = ge.createObject('pointLight', 'lampe', group, (5, 6, 7))
cube = ge.createObject('cube')
assert near(ge.getWorldTranslation(lamp), (5, 6, 7)) and ge.getParent(lamp) == group and ge.getType(cube) == 'Shape'
assert ge.getNodeByIndexPath(ge.getIndexPath(lamp)) == lamp and ge.getNodeByIndexPath('9>') is None

assert ge.getProperty(lamp, 'range') == 500 and ge.getProperty(lamp, 'color') == [1, 1, 1]
ge.setProperty(lamp, 'range', 12.5); ge.setProperty(lamp, 'color', (1, 0.5, 0)); ge.setProperty(lamp, 'type', 'spot')
assert ge.getAttribute(lamp, 'color') == '1 0.5 0' and ge.getAttribute(lamp, 'coneAngle') == '60'
p = ge.getProperties(lamp)
assert p['range'] == 12.5 and p['emitDiffuse'] is True and p['minuteOfDayStart'] is None and 'castsShadows' not in p, p
ge.setProperty(lamp, 'depthMapResolution', 2048)
assert ge.getAttributes(lamp)['depthMapResolution'] == '2048'
ge.setProperty(cube, 'castsShadows', False); ge.setProperty(cube, 'decalLayer', 2); ge.setProperty(cube, 'objectMask', 0xff)
assert ge.getAttribute(cube, 'castsShadows') == 'false' and ge.getAttribute(cube, 'objectMask') == '0xff'
ge.setProperty(cube, 'decalLayer', 0)
assert ge.getAttribute(cube, 'decalLayer') is None
ge.setProperty(cube, 'minuteOfDayStart', 60); ge.clearVisibilityCondition(cube)
assert ge.getProperty(cube, 'minuteOfDayStart') is None
for name, bad in (('castsShadows', 1), ('decalLayer', 1.5), ('objectMask', -1), ('clipDistance', 'weit'), ('range', 5)):
    assert fails(ge.setProperty, cube, name, bad), name
assert fails(ge.setProperty, lamp, 'type', 'laser') and fails(ge.setProperty, lamp, 'color', (1, 2))

assert ge.getRigidBody(cube) == 'none' and ge.getCollisionFilter(cube) == (0xff, 0xff)
ge.setRigidBody(cube, 'dynamic'); ge.setCollisionFilter(cube, 0x10, 0x20); ge.setProperty(cube, 'density', 2)
mass, center = ge.getMass(cube)
assert ge.getRigidBody(cube) == 'dynamic' and ge.getCollisionFilter(cube) == (16, 32) and near(mass, 2) and near(center, (0, 0, 0))
assert fails(ge.setRigidBody, lamp, 'static') and fails(ge.setRigidBody, cube, 'fest')

ge.setUserAttribute(cube, 'anzahl', 3); ge.setUserAttribute(cube, 'offen', True); ge.setUserAttribute(cube, 'faktor', 1.5)
ge.setUserAttribute(cube, 'onCreate', 'Mod.onCreate', 'scriptCallback')
ge.setUserAttribute(cube, 'faktor', 2); ge.setUserAttribute(cube, 'onCreate', 'Mod.neu')
assert ge.getUserAttributes(cube) == {'anzahl': 3, 'offen': True, 'faktor': 2.0, 'onCreate': 'Mod.neu'}, ge.getUserAttributes(cube)
assert [ge.getUserAttributeType(cube, n) for n in ('anzahl', 'faktor', 'onCreate', 'x')] == ['integer', 'float', 'scriptCallback', None]
ge.removeUserAttribute(cube, 'anzahl')
assert 'anzahl' not in ge.getUserAttributes(cube)
assert fails(ge.removeUserAttribute, cube, 'anzahl') and fails(ge.setUserAttribute, cube, 'offen', 'ja') and fails(ge.setUserAttribute, cube, 'n', 1, 'zahl')
assert fails(ge.createObject, 'baum') and ge.getSelected() == []
",
    );
    assert!(map.undo() && !map.can_undo());
    assert!(map.find_by_name("lampe").is_none());
}

#[test]
fn materials_are_created_edited_and_assigned() {
    let mut map = doc();
    exec(
        &mut map,
        "cube = ge.createObject('cube')
[base] = ge.getNodeMaterials(cube)
steel = ge.createMaterial('stahl')
ge.setMaterialAttribute(steel, 'diffuseColor', '0.2 0.2 0.2 1')
ge.setMaterialTexture(steel, 'Normalmap', 'tex/stahl_normal.png')
ge.setMaterialShader(steel, '$data/shaders/vehicleShader.xml', 'secondUV')
ge.setMaterialParameter(steel, 'scratches', '0.5 0 0 0')
ge.setMaterialCustomMap(steel, 'detail', 'tex/detail.png')
m = ge.getMaterial(steel)
assert m['name'] == 'stahl' and m['textures'] == {'Normalmap': 'tex/stahl_normal.png'} and m['customMaps'] == {'detail': 'tex/detail.png'}, m
assert m['shader'].endswith('vehicleShader.xml') and m['variation'] == 'secondUV' and m['parameters'] == {'scratches': '0.5 0 0 0'}
ge.setNodeMaterial(cube, steel)
assert ge.getNodeMaterials(cube) == [steel]
copy = ge.createMaterial('kopie', steel)
c = ge.getMaterial(copy)
assert copy != steel and c['name'] == 'kopie' and c['parameters'] == m['parameters'] and c['textures'] == m['textures']
ge.setInstanceParameter(cube, 'colorScale', '1 0.5 0')
assert ge.getInstanceParameters(cube) == [(0, 'colorScale', '1 0.5 0')]
ge.setInstanceParameter(cube, 'colorScale', None)
assert ge.getInstanceParameters(cube) == []
ge.deleteMaterial(base)
assert ge.replaceMaterial(steel, copy) == 1 and ge.getNodeMaterials(cube) == [copy] and ge.getMaterials() == [(copy, 'kopie')]
assert fails(ge.getMaterial, 999) and fails(ge.setMaterialTexture, copy, 'Farbe', 'x.png') and fails(ge.setMaterialAttribute, copy, 'materialId', '7')
try:
    ge.deleteMaterial(copy)
    raise AssertionError('benutztes Material gelöscht')
except RuntimeError:
    pass
",
    );
    assert!(map.undo() && !map.can_undo());
    assert!(map.materials().is_empty());
}

#[test]
fn nodes_are_grouped_and_frozen() {
    let mut map = doc();
    exec(
        &mut map,
        "a = ge.createObject('cube', 'a', position=(4, 0, 0))
b = ge.createObject('cube', 'b', position=(9, 0, 0))
ge.setRotation(a, 0, 30, 0)
box = ge.getBoundingBox(b)
g = ge.groupNodes([b, a])
assert ge.getName(g) == 'Group' and ge.getChildren(g) == [a, b] and ge.getSelected() == [g]
assert ge.freezeTransforms([a, b], translation=False) == []
assert ge.getRotation(a) == (0, 0, 0) and ge.getTranslation(a) == (4, 0, 0) and ge.getBoundingBox(b) == box
lamp = ge.createObject('pointLight', position=(1, 0, 0))
assert [n for n, _ in ge.freezeTransforms([lamp])] == [lamp]
m = ge.createMaterial('m')
try:
    ge.autocompleteMaterial(m)
    raise AssertionError('ohne Diffuse Map')
except RuntimeError:
    pass
ge.setMaterialTexture(m, 'Texture', 'fehlt/holz_diffuse.png')
assert ge.autocompleteMaterial(m) == {'Normalmap': '$data/shared/default_normal.png', 'Glossmap': '$data/shared/default_specular.png'}
assert ge.autocompleteMaterial(m) == {}
",
    );
    assert!(map.undo() && !map.can_undo());
}

/// Jede Funktion des Moduls steht in der Übersicht am Anfang von `api.rs`.
#[test]
fn every_function_is_documented() {
    let docs: String = include_str!("../src/api.rs").lines().filter(|l| l.starts_with("//!")).collect::<Vec<_>>().join("\n");
    let mut map = doc();
    let script = Script::from_source("import betterGE as ge\nprint('\\n'.join(n for n in dir(ge) if '_' not in n and n[0].islower()))".into(), "test", None);
    let names = run(&script, Context { map: &mut map, terrain_height: None }).unwrap().lines;
    assert!(names.len() > 100);
    let missing: Vec<_> = names.iter().filter(|n| !docs.contains(&format!("`{n}("))).collect();
    // Gruppen nennen den Setter nur zusammen mit dem Getter
    let missing: Vec<_> = missing.into_iter().filter(|n| !matches!(n.as_str(), "setTranslation" | "setRotation" | "setScale")).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn mod_data_is_edited_checked_packed_and_undone() {
    let base = std::env::temp_dir().join(format!("scripting-mod-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("FS25_test");
    std::fs::create_dir_all(&dir).unwrap();
    let desc = "<modDesc descVersion=\"100\">\n    <author>A</author>\n    <version>1.0.0.0</version>\n    <title><en>T</en></title>\n    <description><en>D</en></description>\n    <iconFilename>icon.dds</iconFilename>\n</modDesc>\n";
    std::fs::write(dir.join("modDesc.xml"), desc).unwrap();
    std::fs::write(dir.join("icon.dds"), "x").unwrap();
    std::fs::write(dir.join("a.xml"), "<placeable><storeData><name>N</name><price>5</price></storeData></placeable>").unwrap();
    std::fs::write(dir.join("a.i3d"), "<i3D name=\"a\" version=\"1.6\"><Scene/></i3D>").unwrap();
    let opts = OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false };
    let mut map = MapDocument::open_with(dir.join("a.i3d"), opts).unwrap();
    exec(
        &mut map,
        "
ge.setModValue('author', 'Max')
ge.setModValue('multiplayer', True)
ge.setModText('title', 'de', 'Titel')
ge.addStoreItem('a.xml')
ge.setStoreValue('a.xml', 'price', 1200)
ge.addModMap('TestMap', 'fehlt.xml')
m = ge.getModData()
assert (m['name'], m['author'], m['multiplayer'], m['title']) == ('FS25_test', 'Max', True, {'en': 'T', 'de': 'Titel'}), m
assert m['storeItems'][0]['price'] == '1200' and m['maps'][0]['configFilename'] == 'fehlt.xml', m
assert [f[:2] for f in ge.checkMod()] == [('error', 'File missing: fehlt.xml')], ge.checkMod()
assert fails(ge.setModValue, 'x', 1) and fails(ge.setStoreValue, 'b.xml', 'price', 1)
zip = m['path'] + '.zip'
assert ge.packMod(zip) == 4
try:
    ge.packMod(zip)
    assert False
except RuntimeError:
    pass
",
    );
    assert!(map.undo() && !map.can_undo() && !map.xml_files_dirty());
    assert_eq!(std::fs::read_to_string(dir.join("modDesc.xml")).unwrap(), desc);
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn animations_are_created_edited_and_undone_in_one_step() {
    let mut map = doc();
    exec(
        &mut map,
        "
n = ge.findByName('group')
assert ge.getAnimationClips() == []
ge.createAnimationClip('auf', 1000)
assert ge.getAnimationClips() == [('characterSet', 'auf', 1000.0)]
ge.setKeyframe('auf', n, 0)
ge.setKeyframe('auf', n, 1000, rotation=(0, 130, 0))
assert ge.getAnimatedNodes('auf') == [n]
keys = ge.getKeyframes('auf', n)
assert [k['time'] for k in keys] == [0, 1000] and 'scale' not in keys[0]
assert near(keys[1]['rotation'], (0, 130, 0)) and near(keys[1]['translation'], (100, 0, 0))
(node, t, r, s), = ge.getAnimationPose('auf', 500)
assert node == n and near(r, (0, 110, 0)) and near(ge.getRotation(n), (0, 90, 0))
ge.moveKeyframe('auf', n, 1000, 400)
assert [k['time'] for k in ge.getKeyframes('auf', n)] == [0, 400]
assert fails(ge.moveKeyframe, 'auf', n, 5, 6) and fails(ge.getKeyframes, 'fehlt', n)
ge.setKeyframe('auf', n, 200, scale=(2, 2, 2))
assert [k['scale'][0] for k in ge.getKeyframes('auf', n)] == [1, 2, 1]
ge.deleteKeyframe('auf', n, 200)
ge.setAnimationClipDuration('auf', 400)
assert len(ge.getKeyframes('auf', n)) == 2 and ge.getAnimationClips()[0][2] == 400
ge.createAnimationClip('zu', 10)
ge.deleteAnimationClip('zu')
",
    );
    assert_eq!(map.animation().unwrap().sets[0].clips.len(), 1);
    assert!(map.undo() && !map.can_undo());
    assert!(map.animation().is_none() && !map.is_modified());
}

#[test]
fn mesh_numbers_and_checks_are_readable() {
    let mut map = doc();
    exec(
        &mut map,
        "cube = ge.createObject('cube')
info = ge.getMeshInfo(cube)
assert (info['vertices'], info['triangles'], len(info['subsets'])) == (24, 12, 1), info
assert info['subsets'][0]['material']['name'] and info['uvSets'][0]['index'] == 0
assert 'Normals' in info['optionNames'] and info['rigidBody'] == 'none' and info['bones'] == []
assert all(b > a for a, b in zip(info['boundsMin'], info['boundsMax']))
checks = ge.getMeshChecks(cube)
assert [c['count'] for c in info['checks']] == [len(c['items']) for c in checks]
assert not [c for c in checks if c['severity'] != 'hint'], checks
assert fails(ge.getMeshInfo, ge.findByName('group')) and fails(ge.getMeshChecks, 99999)",
    );
}

#[test]
fn attributes_are_transferred_between_nodes() {
    let mut map = doc();
    exec(
        &mut map,
        r#"
src = ge.createObject("cube", name="src", position=(5, 0, 0))
a = ge.createObject("cube", name="a")
light = ge.createObject("pointLight", name="light")
ge.setProperty(src, "clipDistance", 80)
ge.setRigidBody(src, "static")
ge.setUserAttribute(src, "score", 3)
skipped = ge.transferAttributes(src, [a, light])
assert skipped == {"rigidBody": 1, "shape": 1, "material": 1}, skipped
assert ge.getRigidBody(a) == "static" and ge.getProperty(light, "clipDistance") == 80
assert ge.getUserAttributes(a) == ge.getUserAttributes(src)
assert near(ge.getTranslation(a), (0, 0, 0))
ge.transferAttributes(src, a, groups=["transform"])
assert near(ge.getTranslation(a), (5, 0, 0))
assert fails(ge.transferAttributes, src, a, groups=["quatsch"])
"#,
    );
}

#[test]
fn map_check_from_python() {
    let (dir, mut map) = terrain_map("scripting-check");
    exec(
        &mut map,
        "found = ge.checkMap()
assert [(f['check'], f['severity'], f['node']) for f in found] == [('startPoint', 'error', None)], found
assert ge.getStartPoint() is None and ge.countTrees() == {}
n = ge.createStartPoint(5, -5)
assert ge.getStartPoint() == n and near(ge.getWorldTranslation(n), (5, 0, -5))
assert ge.checkMap(['startPoint']) == []
assert fails(ge.checkMap, ['quatsch'])
a = ge.createTransformGroup('dyn'); b = ge.createTransformGroup('body', a)
ge.setRigidBody(a, 'dynamic'); ge.setRigidBody(b, 'static')
assert [f['node'] for f in ge.checkMap(['rigidBodies'])] == [b]
assert ge.placeOnGround() == 0
",
    );
    assert!(map.undo() && map.start_point().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn buildings_and_boundary_from_python() {
    let (dir, mut map) = terrain_map("scripting-placed");
    std::fs::write(dir.join("map.xml"), "<map>\n    <filename>t.i3d</filename>\n</map>\n").unwrap();
    std::fs::write(dir.join("shed.i3d"), r#"<i3D name="shed" version="1.6"><Files/><Materials/><Scene><TransformGroup name="shed" nodeId="1"/></Scene></i3D>"#).unwrap();
    std::fs::write(dir.join("shed.xml"), "<placeable><storeData/><base><filename>shed.i3d</filename></base></placeable>").unwrap();
    exec(
        &mut map,
        "assert ge.getPlaceables() == [] and ge.getPlaceablesFile() is None and ge.getBuildBoundary() is None
n = ge.placePlaceable('shed.xml', 3, 0, 4, yaw=90)
assert near(ge.getWorldTranslation(n), (3, 0, 4)) and near(ge.getWorldRotation(n), (0, 90, 0), 0.01)
c = ge.duplicatePlaceable(n)
placed = ge.getPlaceables()
assert [p['node'] for p in placed] == [n, c] and placed[0]['uniqueId'] != placed[1]['uniqueId']
assert placed[1]['xmlFilename'] == 'shed.xml' and ge.getPlaceablesFile().endswith('/placeables.xml')
assert ge.checkPlaceables() == [], ge.checkPlaceables()
ge.delete(c)
assert [f[0] for f in ge.checkPlaceables()] == ['error']
assert ge.removeOrphanedPlaceables() == 1 and ge.completePlaceables() == (0, 0)
ge.setBuildBoundary([(0, 0), (10, 0), (10, 10)])
assert ge.getBuildBoundary() == [(0, 0), (10, 0), (10, 10)]
try:
    ge.setBuildBoundary([(0, 0)]); assert False
except RuntimeError:
    pass
",
    );
    assert_eq!(map.save_xml_files().unwrap().len(), 2);
    assert!(map.undo() && map.placed_nodes().is_empty() && map.boundary().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn old_fields_and_building_lights_are_scriptable() {
    let mut map = doc();
    let before = map.document().write();
    exec(
        &mut map,
        "
old = ge.createTransformGroup('field03')
dims = ge.createTransformGroup('fieldDimensions', old)
for x, z, w, l in ((0, 0, 100, 40), (0, 40, 30, 60)):
    c = ge.createTransformGroup('c', dims); ge.setTranslation(c, x + w, 0, z)
    for dx, dz in ((-w, 0), (-w, l)):
        ge.setTranslation(ge.createTransformGroup('p', c), dx, 0, dz)
assert ge.convertOldFields([]) == []
fields = ge.convertOldFields(old)
assert [ge.getName(f) for f in fields] == ['field03'] and len(ge.getFieldPoints(fields[0])) == 6
assert ge.isNode(old)
ge.convertOldFields(deleteOld=True)
assert not ge.isNode(old)
",
    );
    assert!(map.undo());
    assert_eq!(map.document().write(), before);

    let dir = std::env::temp_dir().join(format!("scripting-lights-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.i3d"), r#"<i3D name="a" version="1.6"><Files/><Materials/><Scene><TransformGroup name="a" nodeId="1"><TransformGroup name="lamp" translation="0 5 0" nodeId="2"/></TransformGroup></Scene></i3D>"#).unwrap();
    std::fs::write(dir.join("a.xml"), "<placeable><base><filename>a.i3d</filename></base></placeable>").unwrap();
    std::fs::write(dir.join("lamp.xml"), r#"<light><filename>lamp.i3d</filename><defaultLight node="0"/></light>"#).unwrap();
    std::fs::write(dir.join("lamp.i3d"), r#"<i3D name="lamp" version="1.6"><Scene><TransformGroup name="lamp" nodeId="1"/></Scene></i3D>"#).unwrap();
    let mut map = MapDocument::open_with(dir.join("a.i3d"), OpenOptions { paths: PathConfig::default(), load_shapes: false }).unwrap();
    exec(
        &mut map,
        "
lamp = ge.findByName('lamp')
assert ge.addLightGroup('night') == 1
assert ge.addLamps(lamp, 'lamp.xml', color=(1, 0, 0)) == (1, 0)
assert ge.createRealLights(1, {'direction': 'Lamp', 'high_range': 12, 'fill': None}) == 1
l = ge.getLights()
assert l['lamps'][0]['node'] == lamp and near(l['lamps'][0]['color'], (1, 0, 0)), l
assert [r['high'] for r in l['realLights']] == [False, True] and l['groups'][0]['switch'] == 'night' and l['problems'] == [], l
spot = ge.findByName('realLightsHigh01')
assert near(ge.getWorldTranslation(spot), (0, 4.9, 0)) and ge.getAttribute(spot, 'range') == '12'
assert fails(ge.addLightGroup, 'x')
",
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn environment_is_previewed_and_saved_without_changing_the_map() {
    let dir = std::env::temp_dir().join(format!("betterGE_api_environment_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("modDesc.xml"), "<modDesc/>").unwrap();
    std::fs::write(dir.join("map.xml"), "<map><environment filename=\"environment.xml\"/></map>").unwrap();
    let presets = "<clouds><presets><preset id=\"A\"><cloudType densityScale=\"0.01\"/></preset><preset id=\"B\"/></presets></clouds><rain><presets><preset id=\"R\" typeId=\"RAIN\"/></presets></rain>";
    std::fs::write(dir.join("environment.xml"), format!("<environment><weather>{presets}</weather></environment>")).unwrap();
    std::fs::write(dir.join("map.i3d"), "<i3D name=\"t\" version=\"1.6\"><Scene/></i3D>").unwrap();
    let mut map = MapDocument::open(dir.join("map.i3d")).unwrap();
    exec(
        &mut map,
        "
e = ge.getEnvironment()
assert not e['enabled'] and e['source'] == 'map' and e['clouds'][0] == 'A', e
ge.setEnvironment(enabled=True, hour=19.5, month=1, day=10, weather='RAIN', clouds=('A', 'B', 0.25), rain='R', wind=0.5)
e = ge.getEnvironment()
assert (e['enabled'], e['hour'], e['month'], e['day'], e['season'], e['weather']) == (True, 19.5, 1, 10, 'winter', 'RAIN'), e
assert e['clouds'] == ('A', 'B', 0.25) and e['rain'][0] == 'R' and e['wetness'] == 1 and e['wind'] == 0.5, e
assert fails(ge.setEnvironment, hour=25) and fails(ge.setEnvironment, month=2, day=30) and fails(ge.setEnvironment, weather='FOO')
assert fails(ge.setEnvironment, hour=3, clouds='FEHLT') and ge.getEnvironment()['hour'] == 19.5
ge.setEnvironment(rain='')
assert ge.getEnvironment()['rain'][0] == ''
assert ge.getEnvironmentPresets('clouds') == ['A', 'B'] and fails(ge.getEnvironmentPresets, 'foo')
key = 'densityScale'
ge.setEnvironmentPreset('clouds', 'A', key, 0.03)
assert near(ge.getEnvironmentPreset('clouds', 'A')[key], 0.03)
ge.revertEnvironment()
assert near(ge.getEnvironmentPreset('clouds', 'A')[key], 0.01)
ge.setEnvironmentPreset('clouds', 'A', key, 0.02)
assert ge.saveEnvironment().endswith('environment.xml')
",
    );
    assert!(!map.is_modified() && !map.can_undo());
    assert!(std::fs::read_to_string(dir.join("environment.xml")).unwrap().contains("densityScale=\"0.02\""));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn config_preview_is_requested_with_checked_values() {
    let mut map = doc();
    exec(
        &mut map,
        r#"
ge.setConfigPreview(configs={"wheelConfiguration": 2}, colors={"baseColorConfiguration": (0.5, 0, 0), "rimColorConfiguration": "FENDT_RED1"}, brand="TRELLEBORG", tire="TM900", fold=0.5)
assert fails(ge.setConfigPreview, True, "fehlt.xml") and fails(ge.setConfigPreview, fold=2)
assert fails(ge.setConfigPreview, configs={"wheelConfiguration": 0})
assert fails(ge.setConfigPreview, colors={"rimColorConfiguration": (2, 0, 0)})
"#,
    );
    let p = scripting::take_config_preview().unwrap();
    assert!(p.enabled && p.xml.is_none() && scripting::take_config_preview().is_none());
    assert_eq!((p.brand.as_deref(), p.tire.as_deref()), (Some("TRELLEBORG"), Some("TM900")));
    let colors = [("baseColorConfiguration", scripting::PreviewColor::Rgb([0.5, 0.0, 0.0])), ("rimColorConfiguration", scripting::PreviewColor::Name("FENDT_RED1".into()))];
    assert_eq!(p.colors, colors.map(|(g, c)| (g.to_string(), c)));
    assert_eq!((p.configs, p.fold, p.pipe), (vec![("wheelConfiguration".to_string(), 2)], Some(0.5), None));
}

#[test]
fn icons_are_ordered_with_checked_options() {
    let dir = std::env::temp_dir().join(format!("bettereditor-py-icon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("alt.dds"), b"x").unwrap();
    let folder = dir.to_string_lossy().replace('\\', "/");
    let mut map = doc();
    exec(
        &mut map,
        &format!(
            r#"
d = "{folder}"
cube = ge.createObject("cube")
assert ge.renderIcon(d + "/neu.dds").endswith("/neu.dds")
ge.renderIcon(d + "/icon.png", cube, kind="mod", cameraY=-200, margin=12, size=256, background=(10, 20, 30))
ge.renderIcon(d + "/alt.dds", [cube], overwrite=True, background=None)
try:
    ge.renderIcon(d + "/alt.dds")
    raise AssertionError("ohne Rückfrage überschrieben")
except RuntimeError as e:
    assert "already exists" in str(e)
assert fails(ge.renderIcon, d + "/a.jpg") and fails(ge.renderIcon, d + "/a.dds", 99999)
assert fails(ge.renderIcon, d + "/a.dds", kind="quatsch") and fails(ge.renderIcon, d + "/a.dds", cameraZ=3)
"#
        ),
    );
    let jobs = scripting::take_icon_jobs();
    assert_eq!(jobs.len(), 3);
    assert!(jobs[0].nodes.is_empty() && jobs[0].options == scene::icon::IconOptions::default());
    let o = &jobs[1].options;
    assert_eq!((o.camera_y, o.margin, o.size, o.center, o.dds, o.png), (-200.0, 12.0, 256, true, false, true));
    assert_eq!((o.backdrop.clone(), jobs[1].nodes.len()), (scene::icon::Backdrop::Color([10, 20, 30]), 1));
    assert!(jobs[2].overwrite && scripting::take_icon_jobs().is_empty());
    // Ein gescheitertes Skript bestellt nichts
    let script = Script::from_source(format!("import betterGE as ge\nge.renderIcon('{folder}/x.dds')\nraise ValueError()"), "test", None);
    assert!(run(&script, Context { map: &mut map, terrain_height: None }).is_err());
    assert!(scripting::take_icon_jobs().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nav_meshes() {
    let mut map = MapDocument::open(concat!(env!("CARGO_MANIFEST_DIR"), "/../scene/tests/navmesh/objects.i3d")).unwrap();
    let before = map.node_count();
    exec(
        &mut map,
        r#"
n = ge.createNavMesh("stall", mask=1, minRegionSize=0, maxEdgeError=1.3)
assert ge.getType(n) == "NavigationMesh" and ge.getName(n) == "stall"
mesh, vorbild = ge.getNavMesh(n), ge.getNavMesh(ge.findByName("m1"))
assert mesh == vorbild and len(mesh["polygons"]) == 9
one = ge.createNavMesh(target=n, nodes=[ge.findByName("mask1")])
assert one == n and len(ge.getNavMesh(n)["polygons"]) == 1 and ge.getNavMesh(n)["neighbours"] == [[None] * 4]
ge.createNavMesh(target=n, animal="pig", mask=0xff, minRegionSize=0)
assert abs(ge.getNavMesh(n)["cellSize"] - 0.15) < 1e-6
assert ge.getNavMesh(ge.findByName("mask1")) is None
assert fails(ge.createNavMesh, animal="DRAGON") and fails(ge.createNavMesh, zelle=1) and fails(ge.createNavMesh, nodes=[])
assert fails(ge.createNavMesh, target=ge.findByName("mask1"))
"#,
    );
    assert_eq!(map.node_count(), before + 1);
    assert!(map.undo());
    assert_eq!(map.node_count(), before);
}
