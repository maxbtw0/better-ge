//! Bodentexturen anlegen/löschen auf einer synthetischen Mini-Map (Weights 64²).

use std::path::{Path, PathBuf};

use scene::ground_textures::{NewGroundTexture, NewLayer};
use scene::{MapDocument, OpenOptions, PathConfig};
use terrain::Grid;

const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="3" filename="tex/grass_diffuse.png"/>
    <File fileId="10" filename="data/grass_weight.png"/>
    <File fileId="11" filename="data/sand01_weight.png"/>
    <File fileId="12" filename="data/sand02_weight.png"/>
    <File fileId="13" filename="data/rock_weight.png"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <LayerAttributes>
          <LayerAttribute name="color" type="float_linearRGB"/>
          <LayerAttribute name="materialId" type="enum" enumValues="field:0;dirt:1;asphalt:7;"/>
          <LayerAttribute name="aiDriveCost" type="float" minValue="-1" maxValue="100"/>
        </LayerAttributes>
        <Layer name="grass" detailMapId="3" weightMapId="10" attributes="0.1 0.2 0.3 1 4"/>
        <Layer name="sand01" weightMapId="11"/>
        <Layer name="sand02" weightMapId="12"/>
        <Layer name="rock" weightMapId="13"/>
        <CombinedLayer name="SAND" layers="sand01;sand02" noiseFrequency="2"/>
      </Layers>
    </TerrainTransformGroup>
  </Scene>
</i3D>
"#;

const NAMES: [&str; 4] = ["grass", "sand01", "sand02", "rock"];

/// Linke Hälfte grass, rechte Hälfte sand01 (x < 48) bzw. rock (x ≥ 48).
fn make_map(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), I3D).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &Grid::new(65, 65)).unwrap();
    for (i, n) in NAMES.iter().enumerate() {
        let mut g = Grid::<u8>::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let owner = if x < 32 { 0 } else if x < 48 { 1 } else { 3 };
                g.data[y * 64 + x] = if owner == i { 255 } else { 0 };
            }
        }
        terrain::png_io::save_weight(dir.join(format!("data/{n}_weight.png")), &g).unwrap();
    }
    dir.join("t.i3d")
}

fn open(p: &Path) -> MapDocument {
    let mut map = MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false }).unwrap();
    map.load_heightmap().unwrap();
    let dir = p.parent().unwrap().join("data");
    let maps: Vec<Option<Grid<u8>>> = NAMES.iter().map(|n| terrain::png_io::load_weight(dir.join(format!("{n}_weight.png"))).ok()).collect();
    map.attach_terrain_weights(terrain::weights::pack_weights(&maps).unwrap());
    map
}

fn layer_names(map: &MapDocument) -> Vec<String> {
    map.terrain_layers().unwrap().layers.iter().map(|l| l.name.clone()).collect()
}

#[test]
fn groups_usage_and_attribute_defs() {
    let map = open(&make_map("bettereditor_ground_groups"));
    let l = map.terrain_layers().unwrap();
    let g = l.ground_textures();
    let view: Vec<(&str, Vec<usize>)> = g.iter().map(|g| (g.name.as_str(), g.layers.clone())).collect();
    assert_eq!(view, vec![("SAND", vec![1, 2]), ("grass", vec![0]), ("rock", vec![3])]);
    assert_eq!(map.terrain_layer_usage().unwrap(), vec![32 * 64, 16 * 64, 0, 16 * 64]);
    assert_eq!(l.attribute_defs.iter().map(|d| (d.name.as_str(), d.width())).collect::<Vec<_>>(), vec![("color", 3), ("materialId", 1), ("aiDriveCost", 1)]);
    let parts = scene::split_layer_attributes(&l.attribute_defs, "0.1 0.2 0.3 1 4");
    assert_eq!(parts, vec![vec![0.1, 0.2, 0.3], vec![1.0], vec![4.0]]);
    assert_eq!(scene::join_layer_attributes(&parts), "0.1 0.2 0.3 1 4");
    assert!(matches!(&l.attribute_defs[1].kind, scene::LayerAttributeKind::Enum(v) if v.len() == 3 && v[2] == ("asphalt".into(), 7)));
}

#[test]
fn add_creates_layers_combined_and_empty_weight_maps() {
    let p = make_map("bettereditor_ground_add");
    let mut map = open(&p);
    let tex = NewGroundTexture {
        name: "MUD".into(),
        combined: true,
        noise_frequency: 2.0,
        layers: (1..=2)
            .map(|i| NewLayer {
                name: format!("mud0{i}"),
                diffuse: Some(format!("$data/maps/mapUS/textures/terrain/mud0{i}_diffuse.png")),
                normal: Some(format!("$data/maps/mapUS/textures/terrain/mud0{i}_normal.png")),
                height: None,
                displacement: None,
                attrs: vec![("unitSize".into(), "4".into()), ("detailMapId".into(), "999".into())],
            })
            .collect(),
    };
    let added = map.add_ground_texture(&tex).unwrap();
    assert_eq!(added, vec![4, 5], "hinter den vorhandenen Layern");
    assert!(map.take_changes().terrain_layers_changed);
    let l = map.terrain_layers().unwrap();
    assert_eq!(layer_names(&map), ["grass", "sand01", "sand02", "rock", "mud01", "mud02"]);
    let mud = &l.layers[4];
    assert_eq!(mud.unit_size, 4.0, "Vorgabe der Vorlage");
    assert_eq!(mud.blend_contrast, 0.2, "Standardwert");
    assert!(mud.detail.as_ref().unwrap().ends_with("maps/mapUS/textures/terrain/mud01_diffuse.png"), "{:?}", mud.detail);
    assert!(mud.weight.as_ref().unwrap().ends_with("data/mud01_weight.png"), "Ordner der vorhandenen Weight-Maps");
    assert!(mud.height.is_none() && mud.unresolved.is_empty());
    let c = l.combined.iter().find(|c| c.name == "MUD").expect("CombinedLayer");
    assert_eq!((c.layers.clone(), c.noise_frequency), (vec!["mud01".to_string(), "mud02".into()], 2.0));
    // Name schon vergeben → Suffix
    let again = map.add_ground_texture(&NewGroundTexture { name: "MUD".into(), combined: false, noise_frequency: 2.0, layers: vec![NewLayer { name: "rock".into(), ..Default::default() }] });
    assert_eq!(again.unwrap(), vec![6]);
    assert_eq!(layer_names(&map)[6], "rock_2");
    // Undo/Redo
    assert!(map.undo());
    assert_eq!(layer_names(&map).len(), 6);
    assert!(map.undo());
    assert_eq!(layer_names(&map), NAMES);
    assert!(map.terrain_layers().unwrap().combined.iter().all(|c| c.name != "MUD"));
    assert!(map.redo());
    assert_eq!(layer_names(&map).len(), 6);
    // Speichern schreibt die neuen (leeren) Weight-Maps
    map.save(&p).unwrap();
    let w = terrain::png_io::load_weight(p.parent().unwrap().join("data/mud01_weight.png")).unwrap();
    assert_eq!((w.width, w.height), (64, 64));
    assert!(w.data.iter().all(|&v| v == 0));
    // Wieder öffnen: Layer da
    let map = open(&p);
    assert_eq!(layer_names(&map).len(), 6);
}

#[test]
fn delete_moves_area_to_replacement_and_removes_weight_file() {
    let p = make_map("bettereditor_ground_delete");
    let data = p.parent().unwrap().join("data");
    let mut map = open(&p);
    let before = map.terrain_weights().unwrap().clone();
    // SAND (sand01 + sand02) löschen, Fläche → rock
    let moved = map.delete_ground_texture(&[1, 2], &[3]).unwrap();
    assert_eq!(moved, 16 * 64);
    assert!(map.take_changes().terrain_layers_changed);
    assert_eq!(layer_names(&map), ["grass", "rock"]);
    let l = map.terrain_layers().unwrap();
    assert!(l.combined.is_empty(), "CombinedLayer ohne Layer entfernt");
    assert!(map.files().iter().all(|f| !f.filename.contains("sand")), "Weight-<File>s entfernt");
    assert_eq!(map.terrain_layer_usage().unwrap(), vec![32 * 64, 32 * 64], "rock hat jetzt die Sandfläche, Index 3 → 1");
    let w = map.terrain_weights().unwrap();
    assert_eq!((w.indices[40], w.weights[40]), ([1, 0, 0, 0], [255, 0, 0, 0]));
    // Undo stellt alles exakt wieder her
    assert!(map.undo());
    assert_eq!(layer_names(&map), NAMES);
    assert_eq!(map.terrain_weights().unwrap(), &before);
    assert_eq!(map.terrain_layers().unwrap().combined.len(), 1);
    assert!(map.redo());
    // Speichern: rock bekommt die Sandfläche, sand-Weight-Maps werden gelöscht
    let report = map.save(&p).unwrap();
    assert_eq!(report.deleted_weights.len(), 2, "{report:?}");
    assert!(!data.join("sand01_weight.png").exists() && !data.join("sand02_weight.png").exists());
    let rock = terrain::png_io::load_weight(data.join("rock_weight.png")).unwrap();
    assert!((32..64).all(|x| rock.data[10 * 64 + x] == 255));
    assert!((0..32).all(|x| rock.data[10 * 64 + x] == 0));
    let map = open(&p);
    assert_eq!(layer_names(&map), ["grass", "rock"]);
}

#[test]
fn delete_partially_updates_combined_and_spreads_over_variants() {
    let mut map = open(&make_map("bettereditor_ground_partial"));
    // rock → auf SAND verteilen (Varianten 01/02 in Flecken), danach sand02 allein löschen
    map.delete_ground_texture(&[3], &[1, 2]).unwrap();
    let usage = map.terrain_layer_usage().unwrap();
    assert_eq!(usage.len(), 3);
    assert_eq!(usage[1] + usage[2], 32 * 64, "rock-Fläche + bisheriger Sand");
    assert!(usage[2] > 0, "beide Varianten bekommen Fläche");
    map.delete_ground_texture(&[2], &[1]).unwrap();
    let l = map.terrain_layers().unwrap();
    assert_eq!(l.combined[0].layers, vec!["sand01".to_string()], "CombinedLayer behält die übrige Variante");
    assert_eq!(map.terrain_layer_usage().unwrap(), vec![32 * 64, 32 * 64]);
    // Ersatz darf nicht selbst gelöscht werden
    assert!(map.delete_ground_texture(&[0], &[0]).is_err());
}

#[test]
fn set_file_ref_reuses_or_creates_file() {
    let mut map = open(&make_map("bettereditor_ground_fileref"));
    let node = map.terrain_layers().unwrap().layers[3].node.unwrap();
    map.execute(scene::Command::SetFileRef { node, attr: "detailMapId".into(), filename: Some("tex/grass_diffuse.png".into()) }).unwrap();
    assert_eq!(map.attr(node, "detailMapId").as_deref(), Some("3"), "vorhandene <File> wiederverwendet");
    let n = map.files().len();
    map.execute(scene::Command::SetFileRef { node, attr: "normalMapId".into(), filename: Some("tex/rock_normal.png".into()) }).unwrap();
    assert_eq!(map.files().len(), n + 1);
    assert!(map.terrain_layers().unwrap().layers[3].normal.as_ref().unwrap().ends_with("tex/rock_normal.png"));
    assert!(map.take_changes().terrain_layers_changed);
    map.execute(scene::Command::SetFileRef { node, attr: "normalMapId".into(), filename: None }).unwrap();
    assert!(map.attr(node, "normalMapId").is_none());
}

#[test]
fn template_from_diffuse_finds_maps_and_variants() {
    let dir = std::env::temp_dir().join("bettereditor_ground_tpl");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["dirt01_diffuse.dds", "dirt01_normal.dds", "dirt01_height.dds", "dirt02_diffuse.dds", "dirt02_normal.dds", "dirt04_diffuse.dds", "solo.png"] {
        std::fs::write(dir.join(f), b"x").unwrap();
    }
    let rel = |p: &Path| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
    let t = scene::ground_textures::template_from_diffuse(&dir.join("dirt01_diffuse.dds"), &rel);
    assert_eq!(t.name, "DIRT");
    let v: Vec<_> = t.layers.iter().map(|l| (l.name.as_str(), l.diffuse.as_deref(), l.normal.as_deref(), l.height.as_deref())).collect();
    assert_eq!(
        v,
        vec![
            ("dirt01", Some("dirt01_diffuse.dds"), Some("dirt01_normal.dds"), Some("dirt01_height.dds")),
            ("dirt02", Some("dirt02_diffuse.dds"), Some("dirt02_normal.dds"), None),
        ],
        "dirt04 nach Lücke nicht dabei"
    );
    let t = scene::ground_textures::template_from_diffuse(&dir.join("solo.png"), &rel);
    assert_eq!((t.name.as_str(), t.layers.len(), t.layers[0].normal.as_deref()), ("SOLO", 1, None));
}

/// Vorlagen aus der Referenzmap: ASPHALT mit beiden Varianten, allen Dateien und Einstellungen.
#[test]
fn templates_from_map_us() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
    if !p.exists() {
        return;
    }
    let map = MapDocument::open_with(&p, OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
    let t = scene::ground_textures::templates_from_map(&map, "mapUS");
    assert_eq!(t.len(), 43);
    let a = &t[0];
    assert_eq!((a.name.as_str(), a.layers.len(), a.noise_frequency), ("ASPHALT", 2, 2.0));
    let l = &a.layers[0];
    assert_eq!(l.diffuse.as_deref(), Some("$data/maps/mapUS/textures/terrain/asphalt01_diffuse.png"));
    assert_eq!(l.displacement.as_deref(), Some("$data/maps/mapUS/textures/terrain/asphalt01_displacement.png"));
    assert!(l.attrs.contains(&("attributes".into(), "0.071 0.063 0.063 0 7 4".into())));
    assert!(l.attrs.iter().all(|(k, _)| k != "weightMapId" && k != "detailMapId" && k != "name"));
}

/// Basegame-Katalog (nur mit FS25-Installation).
#[test]
#[ignore = "benötigt FS25"]
fn basegame_catalog_lists_all_maps() {
    let data = PathConfig::default().data_dir;
    let t = std::time::Instant::now();
    let c = scene::ground_textures::basegame_catalog(&data);
    eprintln!("{} Vorlagen in {:.0} ms", c.len(), t.elapsed().as_secs_f64() * 1e3);
    for m in ["mapUS", "mapEU", "mapAS"] {
        assert!(c.iter().any(|t| t.source == m), "{m}");
    }
    assert!(c.iter().all(|t| !t.layers.is_empty() && t.layers.iter().all(|l| l.diffuse.is_some())));
    let eu = c.iter().find(|t| t.source == "mapEU" && t.name == "GRASSDRY");
    assert!(eu.is_some(), "{:?}", c.iter().filter(|t| t.source == "mapEU").map(|t| &t.name).collect::<Vec<_>>());
}
