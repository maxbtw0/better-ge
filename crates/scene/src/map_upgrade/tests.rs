use std::path::{Path, PathBuf};

use i3dxml::Document;

use super::*;

/// Unpacked FS22 map, `BETTER_GE_FS22_MAP=folder`, and FS22 itself in `BETTER_GE_FS22`.
fn sample() -> Option<Source> {
    let root = PathBuf::from(std::env::var_os("BETTER_GE_FS22_MAP")?);
    let old = PathBuf::from(std::env::var_os("BETTER_GE_FS22")?).join("data");
    let desc = configs::load(&root.join("modDesc.xml")).ok()?;
    let configs = desc.iter_tag("map").filter_map(|n| desc.get(n, "configFilename")).map(|c| PathBuf::from(c.as_ref())).collect::<Vec<_>>();
    let config = configs::load(&root.join(&configs[0])).ok()?;
    let scene = config.element_text(config.find(config.root(), "filename")?)?.trim().into();
    Some(Source { root, scene, configs, paths: PathConfig::default(), old })
}

#[test]
#[ignore = "needs an FS22 map"]
fn converts_a_real_map() {
    let source = sample().expect("BETTER_GE_FS22_MAP and BETTER_GE_FS22");
    let mut doc = Document::load(source.root.join(&source.scene)).unwrap();
    let t = std::time::Instant::now();
    let mut p = Proposal::new(source, &doc).unwrap().unwrap();
    if std::env::var_os("BETTER_GE_KEEP").is_some() {
        p.rows.iter_mut().filter(|r| r.kind == Kind::Ground).for_each(|r| r.target = Target::Keep);
    }
    println!("proposal {:?}, region {:?}", t.elapsed(), p.region());
    for r in &p.rows {
        println!("{:?} {:<22} {:>7.3} % {} {} {:?}", r.kind, r.name, r.share * 100.0, if r.sure { " " } else { "?" }, p.target_name(r, r.target), p.lost_states(r));
    }
    let t = std::time::Instant::now();
    let out = p.convert(&mut doc).unwrap();
    println!("convert {:?}\n{}", t.elapsed(), out.log.join("\n"));
    println!("skip {:?}", out.skip);
    if let Some(dest) = std::env::var_os("BETTER_GE_OUT").map(PathBuf::from) {
        for (rel, bytes) in &out.files {
            let file = dest.join(rel);
            std::fs::create_dir_all(file.parent().unwrap_or(Path::new(""))).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        doc.save(dest.join(&p.source.scene)).unwrap();
    }
}

#[test]
fn growth_and_crop_data_move_into_the_foliage_xml() {
    let mut plant = Document::parse(
        r#"<foliageType><foliageLayer cellSize="8" decalLayer="0" shapeSource="rye.i3d">
  <foliageState name="invisible"/><foliageState name="green small"/><foliageState name="harvest ready"/><foliageState name="cut"/>
</foliageLayer></foliageType>"#,
    )
    .unwrap();
    let crops = Document::parse(
        r#"<map><fruitTypes><fruitType name="rye" shownOnMap="true" useForFieldJob="true">
  <harvest minHarvestingGrowthState="3" maxHarvestingGrowthState="3" cutState="4" literPerSqm="1.1"/>
  <growth numGrowthStates="3"/><windrow name="straw" litersPerSqm="3.5"/><destruction canBeDestroyed="true" filterStart="2" filterEnd="4"/>
</fruitType></fruitTypes></map>"#,
    )
    .unwrap();
    let growth = Document::parse(
        r#"<map><growth><seasonal><fruit name="rye" initialState="1-2"><period index="1" plantingAllowed="true"><update range="1-2" add="1"/></period>
  <period index="12"><update range="4" set="4"/></period></fruit></seasonal></growth></map>"#,
    )
    .unwrap();
    let node = |d: &Document, tag: &str| d.iter_tag(tag).next().unwrap();
    let (a, b) = (node(&crops, "fruitType"), node(&growth, "fruit"));
    foliage::upgrade_xml(&mut plant, "rye", Some((crops, a)), Some((growth, b))).unwrap();
    let text = plant.write();
    for part in [
        r#"useForFieldMissions="true""#,
        r#"<harvest litersPerSqm="1.1"/>"#,
        r#"<windrow fillType="straw" litersPerSqm="3.5"/>"#,
        r#"name="harvestReady" isGrowing="true" isHarvestReady="true" isDestructibleByWheel="true""#,
        r#"name="cut" isCut="true""#,
        r#"<seasonal initialState="greenSmall">"#,
        r#"<update startState="invisible" endState="greenSmall"/>"#,
        r#"<update startState="greenSmall" endState="harvestReady"/>"#,
        r#"<period name="LATE_WINTER"/>"#,
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(!text.contains("cellSize") && !text.contains(r#"startState="cut""#), "{text}");
}

#[test]
fn textures_stored_as_dds_come_from_fs25() {
    let dir = std::env::temp_dir().join(format!("better_ge_map_upgrade_{}", std::process::id()));
    for file in ["new/a.dds", "old/a.png", "old/b.png"] {
        let file = dir.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    let paths = PathConfig::with_data_dir(dir.join("new"));
    let source = Source { root: dir.clone(), scene: "map.i3d".into(), configs: vec![], paths, old: dir.join("old") };
    assert_eq!(source.resolve(&dir, "$data/a.png"), dir.join("new/a.png"));
    assert_eq!(source.resolve(&dir, "$data/b.png"), dir.join("old/b.png"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Small map with an own crop, rye and a meadow. Types of the density map: 1 triticale, 2 rye, 3 meadow, 4 deco of FS22.
fn small_map(name: &str) -> (PathBuf, Document, Proposal) {
    let dir = std::env::temp_dir().join(format!("better_ge_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let plant = r#"<foliageType><foliageLayer numDensityMapChannels="4"><foliageState name="invisible"/><foliageState name="harvestReady"/></foliageLayer></foliageType>"#;
    for (file, text) in [
        ("data/foliage/meadow/meadowEU/meadow.xml", plant),
        ("data/foliage/meadow/meadowUS/meadowUS.xml", plant),
        ("data/maps/maps_fillTypes.xml", r#"<map><fillTypes><fillType name="STRAW"/><fillType name="CHAFF"/></fillTypes></map>"#),
        ("mod/triticale.xml", plant),
        ("mod/rye.xml", plant),
        ("mod/meadow.xml", plant),
        ("mod/map.xml", r#"<map><fruitTypes filename="fruits.xml"/><fillTypes filename="fills.xml"/></map>"#),
        (
            "mod/fruits.xml",
            r#"<map><fruitTypes><fruitType name="triticale"><windrow name="TRITICALE_WINDROW"/></fruitType><fruitType name="rye"><windrow name="straw"/></fruitType></fruitTypes>
<fruitTypeConverters><fruitTypeConverter name="A"><converter from="TRITICALE" to="CHAFF"/><converter from="TRITICALE" to="GPS"/><converter from="RYE" to="GPS"/></fruitTypeConverter></fruitTypeConverters></map>"#,
        ),
        (
            "mod/fills.xml",
            r#"<map><fillTypeConverters><fillTypeConverter name="TEDDER"><converter from="TRITICALE_WINDROW" to="TRITICALE_HAY"/><converter from="STRAW" to="GPS"/></fillTypeConverter></fillTypeConverters></map>"#,
        ),
    ] {
        let file = dir.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let mut gdm = terrain::Gdm::new(terrain::GdmHeader::new_fs25(64, 10, vec![6], 6).unwrap());
    for t in 1..=4 {
        gdm.set(t as usize, 0, t | 2 << 6);
    }
    std::fs::write(dir.join("mod/fruits.gdm"), gdm.encode()).unwrap();
    let doc = Document::parse(
        r#"<i3D><Files><File fileId="1" filename="fruits.gdm"/><File fileId="2" filename="triticale.xml"/><File fileId="3" filename="rye.xml"/><File fileId="4" filename="meadow.xml"/><File fileId="5" filename="$data/foliage/oldDeco.xml"/></Files>
<Scene><TerrainTransformGroup><FoliageSystem><FoliageMultiLayer densityMapId="1" numChannels="10" numTypeIndexChannels="6"><FoliageType name="triticale" foliageXmlId="2"/><FoliageType name="rye" foliageXmlId="3"/><FoliageType name="meadow" foliageXmlId="4"/><FoliageType name="oldDeco" foliageXmlId="5"/></FoliageMultiLayer></FoliageSystem></TerrainTransformGroup></Scene></i3D>"#,
    )
    .unwrap();
    let paths = PathConfig::with_data_dir(dir.join("data"));
    let source = Source { root: dir.join("mod"), scene: "map.i3d".into(), configs: vec!["map.xml".into()], paths, old: dir.join("old") };
    let terrain = doc.iter_tag("TerrainTransformGroup").next().unwrap();
    let old_plants = foliage::read(&source, &doc, terrain, &file_names(&doc)).unwrap();
    let plants = foliage::templates(&source.paths.data_dir);
    let mut p = Proposal { source, region: Region::Europe, rows: vec![], grounds: vec![], looks: vec![], plants, layers: vec![], old_plants };
    p.suggest();
    (dir, doc, p)
}

#[test]
fn unwanted_crops_disappear_with_their_goods() {
    let (dir, mut doc, mut p) = small_map("no_crop");
    assert_eq!(p.rows.iter().map(|r| r.target).collect::<Vec<_>>()[..2], [Target::Keep; 2]);
    assert!(p.removed_goods().is_empty());
    assert_eq!(p.choices(&p.rows[0])[..2], [Target::Remove, Target::Keep]);
    // Nothing of the old game is left that could stay.
    assert_eq!(p.rows[3].target, Target::Remove);
    assert!(!p.choices(&p.rows[3]).contains(&Target::Keep));
    p.rows[0].target = Target::Remove;
    // Chaff belongs to the game, rye still yields GPS.
    let goods = ["TRITICALE", "TRITICALE_HAY", "TRITICALE_WINDROW"].map(str::to_owned);
    assert_eq!(p.removed_goods(), goods.into());
    assert_eq!(p.kept_scenes().len(), 0);

    let from = Document::parse(
        r#"<i3D><Files><File fileId="1" filename="$data/foliage/meadow/meadowEU/meadow.xml"/></Files><Scene><TerrainTransformGroup><FoliageSystem><FoliageMultiLayer numTypeIndexChannels="6"><FoliageType name="meadow" foliageXmlId="1"/></FoliageMultiLayer></FoliageSystem></TerrainTransformGroup></Scene></i3D>"#,
    )
    .unwrap();
    let node = |d: &Document| d.iter_tag("TerrainTransformGroup").next().unwrap();
    let world = terrain_node::World::nodes(node(&doc), node(&from));
    let mut out = Output::default();
    let placed = foliage::convert(&p, &mut Merge::new(&mut doc, &from), &world, &mut out).unwrap();
    assert_eq!(placed.iter().map(|x| x.new.as_deref()).collect::<Vec<_>>(), [None, Some("rye"), Some("meadow"), None]);
    let gdm = terrain::Gdm::decode(&out.files[Path::new("fruits.gdm")]).unwrap();
    assert_eq!((1..=4).map(|x| gdm.get(x, 0)).collect::<Vec<_>>(), [0, 2 | 2 << 6, 1 | 2 << 6, 0]);
    let types = doc.iter_tag("FoliageType").map(|n| doc.get(n, "name").unwrap().into_owned()).collect::<Vec<_>>();
    assert_eq!(types, ["meadow", "rye"]);
    assert!(out.unused.contains(Path::new("triticale.xml")) && !out.files.contains_key(Path::new("triticale.xml")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn meadow_is_the_american_one_on_every_map() {
    let (dir, _, mut p) = small_map("meadow");
    for region in Region::ALL {
        p.set_region(region);
        assert_eq!(p.target_name(&p.rows[2], p.rows[2].target), "meadow/meadowUS/meadowUS", "{region:?}");
    }
    assert_eq!(foliage::standard("$data/foliage/meadow/meadowEU/meadow.xml".into()), "$data/foliage/meadow/meadowUS/meadowUS.xml");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Landersum did not start: the game only finds the farmlands in a layer it keeps at runtime, FS22 needed no such mark.
#[test]
fn info_layers_stay_readable_for_the_game() {
    let (dir, _, p) = small_map("info_layers");
    let layers = |list: &str| Document::parse(format!(r#"<i3D><Files/><Scene><TerrainTransformGroup><Layers>{list}</Layers></TerrainTransformGroup></Scene></i3D>"#)).unwrap();
    let mut doc = layers(r#"<InfoLayer name="farmlands" numChannels="8"/><InfoLayer name="soilMap" numChannels="3" runtime="false"/>"#);
    let from = layers(r#"<InfoLayer name="farmlands" numChannels="8" runtime="true"/>"#);
    let node = |d: &Document| d.iter_tag("Layers").next().unwrap();
    let world = terrain_node::World::nodes(node(&doc), node(&from));
    terrain_node::info_layers(&p, &mut Merge::new(&mut doc, &from), &world, &mut Output::default()).unwrap();
    assert!(doc.iter_tag("InfoLayer").all(|n| doc.get_raw(n, "runtime") == Some("true")), "{}", doc.write());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The game reads `numChannels` and takes four without it, but the stones only have three.
#[test]
fn stones_of_the_plant_lists_keep_their_three_channels() {
    let (dir, _, mut p) = small_map("stones");
    let mut stone = p.old_plants[0].clone();
    (stone.name, stone.single, stone.bits) = ("stone".into(), true, 3);
    p.old_plants.push(stone);
    let lists = r#"<map><decoFoliages><decoFoliage layerName="stone" startChannel="0" numStateChannels="4"/></decoFoliages><paintableFoliages><paintableFoliage layerName="stone" startChannel="0" numChannels="4"/></paintableFoliages></map>"#;
    let text = super::configs::plant_lists(&p, lists);
    assert_eq!(text.matches(r#"numChannels="3""#).count(), 2, "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}
