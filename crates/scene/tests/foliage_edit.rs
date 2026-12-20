//! Foliage-Layer anlegen/umbauen/löschen auf einer Mini-Map (Density Maps 32²).

use std::path::{Path, PathBuf};

use scene::foliage_edit::{FoliageFit, FoliageTarget};
use scene::{MapDocument, OpenOptions, PathConfig};
use terrain::{Gdm, GdmHeader};

/// fruits: 2 Typ-Kanäle + 2 Zustand (max. 3 Typen, 2 belegt); stones: Einzeltyp, 3 Zustandskanäle.
const I3D: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
    <File fileId="1" filename="data/dem.png"/>
    <File fileId="5" filename="data/densityMap_fruits.png"/>
    <File fileId="6" filename="data/densityMap_stones.png"/>
    <File fileId="10" filename="$data/foliage/wheat/wheat.xml"/>
    <File fileId="11" filename="$data/foliage/barley/barley.xml"/>
    <File fileId="12" filename="$data/foliage/stone/stone.xml"/>
  </Files>
  <Scene>
    <TerrainTransformGroup name="terrain" nodeId="1" heightMapId="1" heightScale="255" unitsPerPixel="1">
      <Layers>
        <FoliageSystem cellSize="8" graphicsCellScale="2">
          <FoliageMultiLayer densityMapId="5" numChannels="4" numTypeIndexChannels="2" compressionChannels="2">
            <FoliageType name="wheat" foliageXmlId="10"/>
            <FoliageType name="barley" foliageXmlId="11"/>
          </FoliageMultiLayer>
          <FoliageMultiLayer densityMapId="6" numChannels="3" numTypeIndexChannels="0">
            <FoliageType name="stone" foliageXmlId="12"/>
          </FoliageMultiLayer>
        </FoliageSystem>
      </Layers>
    </TerrainTransformGroup>
  </Scene>
</i3D>
"#;

/// fruits: Zeile 0 Weizen Zustand 3, Zeile 1 Gerste Zustand 2; stones: Zeile 2 Zustand 5.
fn make_map(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("t.i3d"), I3D).unwrap();
    terrain::png_io::save_heightmap(dir.join("data/dem.png"), &terrain::Grid::new(33, 33)).unwrap();
    let mut f = Gdm::new(GdmHeader::new_fs25(32, 4, vec![2], 2).unwrap());
    for x in 0..32 {
        f.set(x, 0, 1 | (3 << 2));
        f.set(x, 1, 2 | (2 << 2));
    }
    std::fs::write(dir.join("data/densityMap_fruits.gdm"), f.encode()).unwrap();
    let mut s = Gdm::new(GdmHeader::new_fs25(32, 3, vec![], 0).unwrap());
    for x in 0..32 {
        s.set(x, 2, 5);
    }
    std::fs::write(dir.join("data/densityMap_stones.gdm"), s.encode()).unwrap();
    dir.join("t.i3d")
}

fn open(p: &Path) -> MapDocument {
    MapDocument::open_with(p, OpenOptions { paths: PathConfig::with_data_dir("C:/nonexistent/data"), load_shapes: false }).unwrap()
}

fn read_gdm(p: &Path) -> Gdm {
    Gdm::decode(&std::fs::read(p).unwrap()).unwrap()
}

fn types(map: &MapDocument, layer: usize) -> Vec<String> {
    map.foliage_system().unwrap().multi_layers[layer].types.iter().map(|t| t.name.clone()).collect()
}

#[test]
fn limit_and_state_channels_are_checked() {
    let mut map = open(&make_map("bettereditor_foliage_limit"));
    let fs = map.foliage_system().unwrap();
    let fruits = &fs.multi_layers[0];
    assert_eq!((fruits.types.len(), fruits.max_types(), fruits.state_channels()), (2, 3, 2));
    assert_eq!(fs.multi_layers[1].max_types(), 1);
    assert_eq!(fruits.fit(3), FoliageFit::StateChannels { needed: 3, available: 2 });
    let e = map.add_foliage_type(&FoliageTarget::Layer(0), "oat", "$data/foliage/oat/oat.xml", 4).unwrap_err();
    assert!(e.to_string().contains("braucht 4 Zustandskanäle"), "{e}");
    assert_eq!(map.add_foliage_type(&FoliageTarget::Layer(0), "oat", "$data/foliage/oat/oat.xml", 2).unwrap(), (0, 3));
    assert!(map.take_changes().foliage_changed);
    assert_eq!(types(&map, 0), ["wheat", "barley", "oat"]);
    // Limit erreicht
    let e = map.add_foliage_type(&FoliageTarget::Layer(0), "rye", "$data/foliage/rye/rye.xml", 2).unwrap_err();
    assert!(e.to_string().contains("Maximale Anzahl Foliage-Typen erreicht (3 von 3)"), "{e}");
    // Einzeltyp-Layer
    let e = map.add_foliage_type(&FoliageTarget::Layer(1), "rock", "$data/foliage/stone/stone.xml", 3).unwrap_err();
    assert!(e.to_string().contains("Einzeltyp-Layer"), "{e}");
    // doppelter Name
    assert!(map.add_foliage_type(&FoliageTarget::Layer(0), "wheat", "x.xml", 1).is_err());
    assert!(map.undo());
    assert_eq!(types(&map, 0), ["wheat", "barley"]);
}

#[test]
fn raising_type_channels_rewrites_gdm() {
    let p = make_map("bettereditor_foliage_raise");
    let mut map = open(&p);
    map.set_foliage_channels(0, 3, 2).unwrap();
    assert!(map.take_changes().foliage_changed);
    let ml = &map.foliage_system().unwrap().multi_layers[0];
    assert_eq!((ml.num_channels, ml.num_type_index_channels, ml.max_types()), (5, 3, 7));
    let node = ml.node.unwrap();
    assert_eq!(map.attr(node, "compressionChannels").as_deref(), Some("3"));
    let img = map.plane(ml.file_id.unwrap()).unwrap();
    assert_eq!((img.get(5, 0), img.get(5, 1), img.get(5, 5)), (1 | (3 << 3), 2 | (2 << 3), 0));
    assert_eq!(map.foliage_usage(0).unwrap(), vec![32, 32]);
    // Undo stellt die alte GDM her
    assert!(map.undo());
    let ml = &map.foliage_system().unwrap().multi_layers[0];
    assert_eq!(ml.num_type_index_channels, 2);
    assert_eq!(map.plane(ml.file_id.unwrap()).unwrap().get(5, 0), 1 | (3 << 2));
    assert!(map.redo());
    // jetzt passen weitere Typen
    for n in ["oat", "rye", "spelt"] {
        map.add_foliage_type(&FoliageTarget::Layer(0), n, &format!("$data/foliage/{n}/{n}.xml"), 2).unwrap();
    }
    assert_eq!(map.foliage_system().unwrap().multi_layers[0].types.len(), 5);
    map.save(&p).unwrap();
    let g = read_gdm(&p.parent().unwrap().join("data/densityMap_fruits.gdm"));
    assert_eq!((g.header.num_channels, g.header.type_index_channels(), g.header.bounds.clone()), (5, Some(3), vec![3]));
    assert_eq!(g.get(7, 1), 2 | (2 << 3));
    // zu viele Kanäle / zu wenige Typ-Kanäle
    let mut map = open(&p);
    assert!(map.set_foliage_channels(0, 15, 2).is_err());
    assert!(map.set_foliage_channels(0, 2, 2).unwrap_err().to_string().contains("5 Typen passen nicht"));
}

#[test]
fn removing_a_type_shifts_later_indices() {
    let p = make_map("bettereditor_foliage_remove");
    let mut map = open(&p);
    map.add_foliage_type(&FoliageTarget::Layer(0), "oat", "$data/foliage/oat/oat.xml", 2).unwrap();
    // Weizen (1) löschen: Gerste 2 → 1
    map.remove_foliage_type(0, 1).unwrap();
    assert_eq!(types(&map, 0), ["barley", "oat"]);
    let id = map.foliage_system().unwrap().multi_layers[0].file_id.unwrap();
    assert_eq!((map.plane(id).unwrap().get(3, 0), map.plane(id).unwrap().get(3, 1)), (0, 1 | (2 << 2)));
    assert!(map.files().iter().all(|f| !f.filename.contains("wheat.xml")), "unbenutzte XML-<File> entfernt");
    assert!(map.undo());
    assert_eq!(types(&map, 0), ["wheat", "barley", "oat"]);
    assert_eq!(map.plane(id).unwrap().get(3, 0), 1 | (3 << 2));
}

#[test]
fn new_layer_creates_gdm_and_deleting_it_removes_the_file() {
    let p = make_map("bettereditor_foliage_new");
    let data = p.parent().unwrap().join("data");
    let mut map = open(&p);
    let (layer, t) = map.add_foliage_type(&FoliageTarget::New { size: 64, type_index_channels: 0 }, "decoBushEU", "$data/foliage/decoBush/decoBushEU/decoBushEU.xml", 4).unwrap();
    assert_eq!((layer, t), (2, 1));
    assert!(map.take_changes().foliage_changed);
    let ml = &map.foliage_system().unwrap().multi_layers[2];
    assert_eq!((ml.num_channels, ml.num_type_index_channels), (4, 0));
    assert!(ml.density_map.as_ref().unwrap().ends_with("data/densityMap_decoBushEU.png"), "Ordner der vorhandenen Density Maps");
    assert_eq!(map.plane(ml.file_id.unwrap()).unwrap().width(), 64);
    // Undo/Redo
    assert!(map.undo());
    assert_eq!(map.foliage_system().unwrap().multi_layers.len(), 2);
    assert!(map.redo());
    map.save(&p).unwrap();
    let g = read_gdm(&data.join("densityMap_decoBushEU.gdm"));
    assert_eq!((g.size(), g.header.num_channels, g.header.type_index_channels(), g.header.num_ranges()), (64, 4, Some(0), 1));
    // Mehrtyp-Layer mit eigener GDM
    let mut map = open(&p);
    map.add_foliage_type(&FoliageTarget::New { size: 32, type_index_channels: 4 }, "crops", "$data/foliage/oat/oat.xml", 5).unwrap();
    let ml = &map.foliage_system().unwrap().multi_layers[3];
    assert_eq!((ml.num_channels, ml.max_types()), (9, 15));
    assert_eq!(map.attr(ml.node.unwrap(), "compressionChannels").as_deref(), Some("4"));
    // letzten Typ von decoBushEU löschen → Layer und Datei weg
    map.remove_foliage_type(2, 1).unwrap();
    assert_eq!(map.foliage_system().unwrap().multi_layers.len(), 3);
    assert!(map.files().iter().all(|f| !f.filename.contains("decoBushEU")));
    let r = map.save(&p).unwrap();
    assert!(!data.join("densityMap_decoBushEU.gdm").exists(), "{r:?}");
    assert!(data.join("densityMap_crops.gdm").exists());
    let map = open(&p);
    assert_eq!(types(&map, 2), ["crops"]);
}

#[test]
fn converting_single_type_layer_to_multi_type() {
    let mut map = open(&make_map("bettereditor_foliage_single"));
    map.set_foliage_channels(1, 2, 3).unwrap();
    let ml = &map.foliage_system().unwrap().multi_layers[1];
    assert_eq!((ml.num_channels, ml.max_types()), (5, 3));
    assert_eq!(map.plane(ml.file_id.unwrap()).unwrap().get(0, 2), 1 | (5 << 2));
    map.add_foliage_type(&FoliageTarget::Layer(1), "rock", "$data/foliage/stone/stone.xml", 3).unwrap();
    assert_eq!(types(&map, 1), ["stone", "rock"]);
}

#[test]
#[ignore = "benötigt FS25"]
fn basegame_foliage_templates() {
    let t = scene::foliage_edit::basegame_foliage(&PathConfig::default().data_dir);
    let get = |n: &str| t.iter().find(|x| x.name == n).unwrap_or_else(|| panic!("{n}"));
    assert_eq!(get("wheat").state_channels, 4);
    assert_eq!(get("potato").state_channels, 5, "Kraut-Layer Offset 4 + 1");
    assert_eq!(get("stone").state_channels, 3);
    assert!(get("wheat").states.len() > 5 && get("wheat").filename == "$data/foliage/wheat/wheat.xml");
    assert!(t.len() >= 40, "{}", t.len());
}
