//! Field Toolkit auf einer synthetischen Mini-Map (64 m Terrain, Planes 256² = 0,25 m/Texel).

use std::path::{Path, PathBuf};

use scene::fields::paint::Severity;
use scene::glam::Vec3;
use scene::{MapDocument, OpenOptions, PathConfig};
use terrain::{Gdm, GdmHeader, Grid, Grle};

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="2" filename="data/infoLayer_farmlands.png"/>
    <File fileId="3" filename="data/densityMap_ground.png"/>
    <File fileId="4" filename="data/densityMap_fruits.png"/>
    <File fileId="5" filename="data/densityMap_stones.png"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <InfoLayer name="farmlands" fileId="2" numChannels="8">
          <Group name="Lands" firstChannel="0" numChannels="8"/>
        </InfoLayer>
        <DetailLayer name="terrainDetail" densityMapId="3" numDensityMapChannels="11" compressionChannels="11">
          <Group name="GroundType" firstChannel="0" numChannels="4">
            <Option value="2" name="Cultivated"/>
          </Group>
          <Group name="GroundAngle" firstChannel="4" numChannels="3"/>
        </DetailLayer>
        <FoliageSystem cellSize="8">
          <FoliageMultiLayer densityMapId="4" numChannels="11" numTypeIndexChannels="6" compressionChannels="6">
            <FoliageType name="wheat"/>
          </FoliageMultiLayer>
          <FoliageMultiLayer densityMapId="5" numChannels="3" numTypeIndexChannels="0">
            <FoliageType name="stone"/>
          </FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
    <TransformGroup name="gameplay" nodeId="2"/>
  </Scene>
</i3D>
"#;

fn make_map(dir: &Path) -> PathBuf {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), I3D).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::new(65, 65)).unwrap();
    std::fs::write(dir.join("data/infoLayer_farmlands.grle"), Grle::new(256, 256).encode().unwrap()).unwrap();
    let ground = Gdm::new(GdmHeader::new_fs25(256, 11, vec![], 0).unwrap());
    std::fs::write(dir.join("data/densityMap_ground.gdm"), ground.encode()).unwrap();
    // Weizen (Typ 1, Zustand 8) und Steine (3) überall
    let mut fruits = Gdm::new(GdmHeader::new_fs25(256, 11, vec![6], 6).unwrap());
    let mut stones = Gdm::new(GdmHeader::new_fs25(256, 3, vec![], 0).unwrap());
    for y in 0..256 {
        for x in 0..256 {
            fruits.set(x, y, 1 | (8 << 6));
            stones.set(x, y, 3);
        }
    }
    std::fs::write(dir.join("data/densityMap_fruits.gdm"), fruits.encode()).unwrap();
    std::fs::write(dir.join("data/densityMap_stones.gdm"), stones.encode()).unwrap();
    dir.join("t.i3d")
}

fn open(p: &Path) -> MapDocument {
    MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false }).unwrap()
}

fn square(x: f32, z: f32, s: f32) -> Vec<Vec3> {
    vec![Vec3::new(x, 0.0, z), Vec3::new(x + s, 0.0, z), Vec3::new(x + s, 0.0, z + s), Vec3::new(x, 0.0, z + s)]
}

fn count(map: &MapDocument, file_id: u32, pred: impl Fn(u32) -> bool) -> usize {
    let p = map.plane(file_id).unwrap();
    (0..p.height()).flat_map(|y| (0..p.width()).map(move |x| (x, y))).filter(|&(x, y)| pred(p.get(x, y))).count()
}

#[test]
fn paint_ground_with_angle_is_one_undo_step() {
    let dir = std::env::temp_dir().join("bettereditor_fields_angle_test");
    let path = make_map(&dir);
    let mut map = open(&path);
    let f = map.create_field(&square(10.0, 10.0, 10.0), Vec3::new(15.0, 0.0, 15.0)).unwrap();
    let r = map.paint_field_ground_with_angle(&[f], 4, Some(5)).unwrap();
    assert_eq!(r.pixels, 1600);
    assert_eq!(count(&map, 3, |v| v & 0xF == 4 && (v >> 4) & 7 == 5), 1600, "Typ in Kanal 0–3, Winkel in 4–6");
    // ohne Winkel bleibt die Richtung erhalten
    map.paint_field_ground_with_angle(&[f], 2, None).unwrap();
    assert_eq!(count(&map, 3, |v| v & 0xF == 2 && (v >> 4) & 7 == 5), 1600);
    assert!(map.undo());
    assert_eq!(count(&map, 3, |v| v & 0xF == 4 && (v >> 4) & 7 == 5), 1600);
    assert!(map.undo(), "Typ + Winkel = ein Schritt");
    assert_eq!(count(&map, 3, |v| v & 0x7F != 0), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paint_clear_farmland_undo_save_validate_sort() {
    let dir = std::env::temp_dir().join("bettereditor_fields_test");
    let path = make_map(&dir);
    let mut map = open(&path);
    let frame = map.terrain_frame().unwrap();
    assert_eq!(frame.size, 64.0);

    // Feld B links unten zuerst anlegen, Feld A rechts oben → Sortieren dreht die Reihenfolge
    let b = map.create_field(&square(10.0, 10.0, 10.0), Vec3::new(15.0, 0.0, 15.0)).unwrap();
    let a = map.create_field(&square(-20.0, -20.0, 10.0), Vec3::new(-15.0, 0.0, -15.0)).unwrap();
    let fields = [a, b];

    let r = map.paint_field_ground(&fields, 2).unwrap();
    assert_eq!(r.pixels, 2 * 40 * 40, "10 m = 40 Texel");
    assert_eq!(count(&map, 3, |v| v & 0xF == 2), 3200);

    let reports = map.clear_field_foliage(&fields).unwrap();
    assert_eq!(reports.len(), 2, "beide Multi-Layer, auch Steine");
    assert!(reports.iter().all(|r| r.pixels == 3200), "{reports:?}");
    assert_eq!(count(&map, 4, |v| v == 0), 3200);
    assert_eq!(count(&map, 5, |v| v == 0), 3200);
    assert!(map.undo());
    assert_eq!(count(&map, 5, |v| v == 0), 0, "Undo stellt Steine wieder her");
    assert!(map.redo());
    assert_eq!(count(&map, 5, |v| v == 0), 3200);

    map.paint_field_farmlands(&fields).unwrap();
    // b ist Index 0 → Farmland 1, a Index 1 → Farmland 2
    assert_eq!(map.farmland_at(15.0, 15.0).unwrap(), 1);
    assert_eq!(map.farmland_at(-15.0, -15.0).unwrap(), 2);
    let issues = map.validate_fields(None).unwrap();
    assert!(issues.iter().all(|i| i.severity < Severity::Error), "{issues:#?}");
    assert!(!issues.iter().any(|i| i.text.contains("erwartet")), "Namen passen zu den Farmland-IDs: {issues:#?}");

    // Sortieren: Zeile mit kleinstem z zuerst → a (z −20) wird field01, Farmland 2 → 1
    map.sort_fields(false).unwrap();
    let set = map.field_set();
    assert_eq!(set.fields.iter().map(|f| (f.node, f.name.as_str())).collect::<Vec<_>>(), vec![(a, "field01"), (b, "field02")]);
    assert_eq!(map.farmland_at(-15.0, -15.0).unwrap(), 1);
    assert_eq!(map.farmland_at(15.0, 15.0).unwrap(), 2);
    assert!(map.validate_fields(None).unwrap().is_empty(), "nach Sortieren sauber");

    // Speichern + neu laden
    let report = map.save(&path).unwrap();
    assert_eq!(report.planes.len(), 4, "{:?}", report.planes);
    assert!(map.dirty_planes().is_empty());
    let mut re = open(&path);
    for id in [2, 3, 4, 5] {
        re.load_plane(id).unwrap();
    }
    assert_eq!(count(&re, 3, |v| v & 0xF == 2), 3200);
    assert_eq!(count(&re, 5, |v| v == 0), 3200);
    assert_eq!(re.farmland_at(-15.0, -15.0).unwrap(), 1);
    assert_eq!(re.field_set().fields.len(), 2);
    // unveränderte Fläche der Fruchtkarte unverändert
    assert_eq!(count(&re, 4, |v| v == (1 | (8 << 6))), 256 * 256 - 3200);
}

#[test]
fn saving_planes_into_protected_dir_is_refused() {
    let dir = std::env::temp_dir().join("bettereditor_fields_protected");
    let path = make_map(&dir);
    let mut map = MapDocument::open_with(&path, OpenOptions { paths: PathConfig { data_dir: dir.join("gamedata"), protected_dirs: vec![dir.join("data")] }, load_shapes: false }).unwrap();
    // Plane-Datei liegt im geschützten Datenordner
    let f = map.create_field(&square(0.0, 0.0, 10.0), Vec3::new(5.0, 0.0, 5.0)).unwrap();
    map.paint_field_ground(&[f], 2).unwrap();
    let before = std::fs::read(dir.join("data/densityMap_ground.gdm")).unwrap();
    let err = map.save(dir.join("t2.i3d")).unwrap_err();
    assert!(matches!(err, scene::SceneError::ProtectedPath(_)), "{err}");
    assert!(!dir.join("t2.i3d").exists(), "nichts geschrieben");
    assert_eq!(std::fs::read(dir.join("data/densityMap_ground.gdm")).unwrap(), before);
}

/// Regression gegen echte GE-Daten (`tests/T8b_fields_ge_repaint`: GE-Field-Toolkit hat „Felder neu malen“ und
/// „Felder in Ackerland verwandeln“ für **alle 78 Felder** ausgeführt und gespeichert). Malen wir dieselben Felder
/// nach, darf sich praktisch nichts mehr ändern – dann setzen wir dieselben Pixel wie GE.
#[test]
fn repainting_ge_result_changes_nothing() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/T8b_fields_ge_repaint/mapUS.i3d");
    if !p.exists() {
        return;
    }
    let mut map = MapDocument::open_with(&p, OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
    let all: Vec<_> = map.field_set().fields.iter().map(|f| f.node).collect();
    assert_eq!(all.len(), 78);
    let farm = map.paint_field_farmlands(&all).unwrap();
    eprintln!("anders als GE: Farmland {} px, Boden folgt", farm.pixels);
    // Rundungsgrenzfälle (f32-Weltpositionen) bei 340 000 bzw. 5,1 Mio. gemalten Pixeln
    assert!(farm.pixels <= 4, "Farmland (GRLE, ½ Texel Vergrößerung): {} Pixel anders als GE", farm.pixels);
    let ground = map.paint_field_ground(&all, 2).unwrap();
    eprintln!("anders als GE: Boden {} px", ground.pixels);
    assert!(ground.pixels <= 16, "Boden (GDM): {} Pixel anders als GE", ground.pixels);
    let issues = map.validate_fields(None).unwrap();
    let errors: Vec<_> = issues.iter().filter(|i| i.severity == Severity::Error).map(|i| i.text.clone()).collect();
    assert!(errors.is_empty(), "{errors:#?}");
}
