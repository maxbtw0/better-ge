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
