use super::*;
use crate::references::tests::{temp_dir, tri_mesh, write_i3d};
use scene::PathConfig;

/// Datenordner mit den Vorlagen `chrome` (samt Detail-Texturen) und den Farben `GRILL` und `RED`.
pub(crate) fn data_dir(tag: &str) -> PathBuf {
    let dir = temp_dir(tag);
    std::fs::create_dir_all(dir.join("shared/detailLibrary")).unwrap();
    std::fs::create_dir_all(dir.join("shared/wheels")).unwrap();
    std::fs::write(
        dir.join("shared/detailLibrary/materialTemplates.xml"),
        r#"<templates>
  <template name="chrome" category="metallic/chrome" colorScale="0.9 0.9 0.9" smoothnessScale="0.8" detailDiffuse="$data/chrome_diffuse.png" detailNormal="$data/chrome_normal.png" detailSpecular="$data/chrome_specular.png"/>
  <template name="calibratedPaint" category="calibrated" clearCoatIntensity="0.1" detailDiffuse="$data/paint_diffuse.png" detailNormal="$data/paint_normal.png" detailSpecular="$data/paint_specular.png"/>
</templates>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("shared/brandMaterialTemplates.xml"),
        r#"<templates parentTemplateDefault="calibratedPaint">
  <template name="GRILL" colorScale="0.3 0.3 0.3" parentTemplate="chrome"/>
  <template name="RED" colorScale="0.6 0 0"/>
</templates>"#,
    )
    .unwrap();
    dir
}

/// Fahrzeug mit einem Mesh, dessen Material-Slot anders heißt als das Material.
pub(crate) fn vehicle(dir: &Path, slot: &str) -> PathBuf {
    let mut mesh = tri_mesh(1, "grid");
    mesh.material_slots = Some(vec![slot.to_string()]);
    write_i3d(
        dir,
        "vehicle",
        r#"<File fileId="1" filename="$data/shaders/vehicleShader.xml"/>"#,
        r#"<Material name="vario700_grid" materialId="1" customShaderId="1"><CustomParameter name="colorScale" value="0 0 0"/></Material>"#,
        r#"<Shape name="grid" shapeId="1" materialIds="1" nodeId="1"/>"#,
        vec![mesh],
    )
}

fn assembled(tag: &str, xml: &str, choose: &[(usize, usize)]) -> MapDocument {
    let dir = data_dir(tag);
    let source = vehicle(&dir, "mainGrid_mat");
    let path = dir.join("vehicle.xml");
    std::fs::write(&path, xml).unwrap();
    let mut config = Config::load(&path).unwrap();
    for &(group, i) in choose {
        config.select(group, i);
    }
    let mut map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&dir), load_shapes: true }).unwrap();
    assemble(&mut map, &path, &config).unwrap();
    map
}

fn value(map: &MapDocument, name: &str) -> Option<String> {
    map.materials()[0].custom_parameters.iter().find(|p| p.0 == name).map(|p| p.1.clone())
}

fn detail(map: &MapDocument, name: &str) -> Option<String> {
    let m = map.materials()[0].custom_maps.iter().find(|m| m.name == name)?;
    map.file(m.file_id).map(|f| f.filename.clone())
}

const DESIGN: &str = r#"<vehicle><designConfigurations title="Design Line"><designConfiguration/>
  <designConfiguration><material materialSlotName="mainGrid_mat" materialTemplateName="GRILL"/></designConfiguration>
  <designConfiguration><material materialSlotName="mainGrid_mat" materialTemplateName="GRILL" materialTemplateUseColorOnly="true"/></designConfiguration>
</designConfigurations></vehicle>"#;

/// Fendt Vario 700: „Design Line“ blieb ohne Wirkung, weil der Slot mit dem Materialnamen verglichen wurde.
#[test]
fn design_configuration_finds_the_material_slot_and_applies_the_whole_template() {
    let map = assembled("design-off", DESIGN, &[]);
    assert_eq!(value(&map, "colorScale").as_deref(), Some("0 0 0"));
    let map = assembled("design-on", DESIGN, &[(0, 1)]);
    assert_eq!(value(&map, "colorScale").as_deref(), Some("0.3 0.3 0.3"));
    assert_eq!(value(&map, "smoothnessScale").as_deref(), Some("0.8"));
    assert_eq!(value(&map, "clearCoatIntensity").as_deref(), Some("0"));
    assert_eq!(detail(&map, "detailDiffuse").as_deref(), Some("$data/chrome_diffuse.png"));
    let map = assembled("design-color", DESIGN, &[(0, 2)]);
    assert_eq!(value(&map, "colorScale").as_deref(), Some("0.3 0.3 0.3"));
    assert_eq!((value(&map, "smoothnessScale"), detail(&map, "detailDiffuse")), (None, None));
}

#[test]
fn color_group_paints_its_slots_with_the_selected_color() {
    let xml = r#"<vehicle><baseColorConfigurations><baseColorConfiguration materialTemplateName="GRILL"/><baseColorConfiguration color="RED"/>
      <material materialSlotName="mainGrid_mat"/></baseColorConfigurations></vehicle>"#;
    let map = assembled("color-0", xml, &[]);
    assert_eq!((value(&map, "colorScale").as_deref(), value(&map, "smoothnessScale").as_deref()), (Some("0.3 0.3 0.3"), Some("0.8")));
    let map = assembled("color-1", xml, &[(0, 1)]);
    assert_eq!((value(&map, "colorScale").as_deref(), value(&map, "smoothnessScale")), (Some("0.6 0 0"), None));
}

fn config(xml: &str) -> Config {
    Config::parse(Document::parse(xml).unwrap())
}

const WHEELS: &str = r#"<vehicle><designConfigurations><designConfiguration/><designConfiguration/></designConfigurations>
  <rimColorConfigurations><rimColorConfiguration/><rimColorConfiguration/></rimColorConfigurations>
  <wheels><wheelConfigurations tireCategories="TRACTOR">
    <tireCombination brand="TRELLEBORG" names="TM800 TM900"/>
    <wheelConfiguration saveId="A"><wheels><wheel dimensions="600_70R30"/><wheel dimensions="650_85R38"/></wheels></wheelConfiguration>
    <wheelConfiguration><tireCombination brand="BKT" names="-"/><wheels baseConfig="A"><wheel/><wheel/></wheels></wheelConfiguration>
  </wheelConfigurations></wheels>
  <motorConfigurations><motorConfiguration name="720"/><motorConfiguration name="722"/></motorConfigurations>
  <consumerConfigurations><consumerConfiguration/><consumerConfiguration/></consumerConfigurations></vehicle>"#;

fn catalog(dir: &str) -> PathBuf {
    let data = data_dir(dir);
    let tire = |path: &str, category: &str| format!(r#"<wheel category="{category}" filename="$data/shared/wheels/tires/{path}.xml"/>"#);
    let all = [
        ("trelleborg/TM900/600_70R30", "TRACTOR"),
        ("trelleborg/TM900/650_85R38", "TRACTOR"),
        ("trelleborg/TM800/650_85R38", "TRACTOR"),
        ("trelleborg/TM1000/600_70R30", "TRACTOR"),
        ("trelleborg/TM1000/650_85R38", "TRACTOR"),
        ("bkt/front/600_70R30", "TRACTOR"),
        ("bkt/rear/650_85R38", "TRACTOR"),
        ("mitas/truck/600_70R30", "TRUCK"),
        ("mitas/truck/650_85R38", "TRUCK"),
    ];
    let text = all.map(|(p, c)| tire(p, c)).concat();
    std::fs::write(data.join("shared/wheels/wheels.xml"), format!("<wheels>{text}</wheels>")).unwrap();
    data
}

#[test]
fn tires_follow_category_list_and_sizes() {
    let catalog = Catalog::load(&catalog("tires")).unwrap();
    let mut c = config(WHEELS);
    let names = |c: &Config| c.tires(&catalog).into_iter().map(|t| format!("{} {}", t.brand, t.name)).collect::<Vec<_>>();
    // TM800 fehlt vorn, TM1000 steht nicht in der Liste, BKT hat nur zusammen beide Größen, MITAS ist ein LKW-Reifen
    assert_eq!(names(&c), ["BKT front", "BKT rear", "TRELLEBORG TM900"]);
    c.tire = Some(("TRELLEBORG".into(), "TM900".into()));
    assert_eq!(c.tire_index(&c.tires(&catalog)), 2);
    let g = c.groups.iter().position(|g| g.tag == "wheelConfiguration").unwrap();
    c.select(g, 1);
    assert_eq!(names(&c), ["TRELLEBORG TM900"], "Variante sperrt BKT");
}

#[test]
fn menu_is_ordered_like_the_shop() {
    let c = config(WHEELS);
    let tags: Vec<_> = menu::Section::ALL.iter().flat_map(|&s| c.menu(s)).map(|g| c.groups[g].tag.as_str()).collect();
    assert_eq!(tags, ["motorConfiguration", "wheelConfiguration", "designConfiguration", "rimColorConfiguration"]);
}

#[test]
fn fixed_brands_switch_to_the_same_variant() {
    let mut c = config(
        r#"<vehicle><wheelConfigurations><wheelConfiguration name="A" brand="BKT"/><wheelConfiguration name="B" brand="BKT"/>
        <wheelConfiguration name="A" brand="NOKIAN"/><wheelConfiguration name="B" brand="NOKIAN"/></wheelConfigurations></vehicle>"#,
    );
    c.select(0, 1);
    assert!(c.select_brand(0, "nokian") && c.groups[0].selected == 3);
    assert!(!c.select_brand(0, "MITAS") && c.groups[0].selected == 3);
}

#[test]
fn twin_wheels_weights_and_rim_offset_are_placed() {
    let dir = data_dir("twin");
    let source = vehicle(&dir, "paint");
    std::fs::write(
        dir.join("wheel.xml"),
        r#"<wheel><default><physics width="0.6"/><tire filename="t.i3d" node="0"/><innerRim filename="i.i3d" node="0"/></default>
        <configurations><configuration id="dual"><innerRim filename="-"/></configuration>
        <configuration id="weight"><additional filename="w.i3d" node="0" offset="0.05" scale="2 1 1"/></configuration></configurations></wheel>"#,
    )
    .unwrap();
    let xml = dir.join("vehicle.xml");
    std::fs::write(
        &xml,
        r#"<vehicle><wheels><rimMaterial materialTemplateName="RED"/><wheel filename="wheel.xml" configId="weight" rimOffset="0.1" isLeft="false">
        <physics driveNode="0>"/><additionalWheel configId="dual" offset="0.2"/></wheel></wheels></vehicle>"#,
    )
    .unwrap();
    let map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&dir), load_shapes: true }).unwrap();
    let plan = Plan::new(&map, &xml, &Config::load(&xml).unwrap()).unwrap();
    let found: Vec<_> = plan.parts.iter().map(|p| (p.file.file_stem().unwrap().to_str().unwrap(), p.local.w_axis.x)).collect();
    let expected = [("t", -0.1), ("i", 0.0), ("w", -0.05), ("t", -0.9)];
    assert_eq!(found.len(), expected.len(), "{found:?}");
    assert!(found.iter().zip(expected).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-5), "{found:?}");
    let rim = plan.parts[1].paints.iter().find(|p| p.0 == "rim_inner_mat").unwrap();
    assert_eq!(rim.1.color(), Some("0.6 0 0"));
}

/// FS25_Fendt700VarioSeries: Die Fahrzeug-XML liegt in `i3d/`, ihre Pfade gelten aber ab dem Mod-Ordner. Auch die
/// Felgen an einem Reifen aus dem Basegame gehören zum Mod.
#[test]
fn mod_files_are_found_from_the_mod_folder() {
    let data = data_dir("mod-root-data");
    std::fs::write(data.join("tire.xml"), r#"<wheel><default><physics width="0.6"/><tire filename="$data/tire.i3d" node="0"/><outerRim filename="$data/rim.i3d" nodeLeft="3|0" nodeRight="3|1"/></default></wheel>"#).unwrap();
    let root = temp_dir("mod-root");
    for dir in ["i3d", "shared"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("modDesc.xml"), "<modDesc/>").unwrap();
    std::fs::write(root.join("shared/hub.xml"), r#"<hub><filename>shared/hub.i3d</filename><nodes left="0" right="1"/></hub>"#).unwrap();
    std::fs::write(root.join("shared/crawler.xml"), r#"<crawler><file name="shared/crawler.i3d" leftNode="0" rightNode="1"/></crawler>"#).unwrap();
    for file in ["hub.i3d", "rim.i3d", "crawler.i3d", "logo.dds"] {
        std::fs::write(root.join("shared").join(file), "").unwrap();
    }
    let source = vehicle(&root.join("i3d"), "paint");
    let xml = root.join("i3d/vehicle.xml");
    std::fs::write(
        &xml,
        r#"<vehicle><wheels><wheel filename="$data/tire.xml"><physics driveNode="0>"/><outerRim filename="shared/rim.i3d" node="1|1|0"/></wheel>
        <hubs><hub linkNode="0>" filename="shared/hub.xml" isLeft="true"/></hubs></wheels>
        <crawlers><crawler filename="shared/crawler.xml" linkWheelNodes="0>" isLeft="true"/></crawlers>
        <designConfigurations><designConfiguration><material materialSlotName="paint"><textures diffuse="shared/logo.dds"/></material></designConfiguration></designConfigurations></vehicle>"#,
    )
    .unwrap();
    let map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&data), load_shapes: true }).unwrap();
    let plan = Plan::new(&map, &xml, &Config::load(&xml).unwrap()).unwrap();
    let files: Vec<_> = plan.parts.iter().map(|p| p.file.clone()).collect();
    assert_eq!(files, [data.join("tire.i3d"), root.join("shared/rim.i3d"), root.join("shared/crawler.i3d"), root.join("shared/hub.i3d")]);
    assert_eq!(plan.parts[1].node.as_deref(), Some("1|1|0"), "Node des Fahrzeugs geht vor nodeLeft der Rad-XML");
    let mut map = map;
    presets::paint(&mut map, &plan.paints, 0).unwrap();
    assert!(map.files().iter().any(|f| Path::new(&f.filename) == root.join("shared/logo.dds")), "{:?}", plan.paints);
}

/// Vario 700: Rohr und Unterbodenleitungen gibt es erst mit Front- und Heckgerät, und was ein Anbaugerät umschaltet,
/// gilt am leeren Traktor nicht.
#[test]
fn parts_for_attached_tools_stay_hidden() {
    let dir = data_dir("tool-hose");
    let scene = r#"<TransformGroup name="pipe" nodeId="1"/><TransformGroup name="lowerLink" nodeId="2"/><TransformGroup name="sign" nodeId="3"/><TransformGroup name="ladder" nodeId="4"/>"#;
    let source = write_i3d(&dir, "vehicle", "", "", scene, vec![]);
    let path = dir.join("vehicle.xml");
    std::fs::write(
        &path,
        r#"<vehicle><base><objectChanges><objectChange node="3>" visibilityActive="false"/></objectChanges></base>
        <attacherJoints><attacherJoint><objectChange node="1>" visibilityActive="false" visibilityInactive="true"/></attacherJoint></attacherJoints>
        <motorConfigurations><motorConfiguration><objectChange node="2>" visibilityActive="true" visibilityInactive="false"/></motorConfiguration><motorConfiguration/></motorConfigurations>
        <connectionHoses><toolConnectorHose mountingNode="0>"/></connectionHoses></vehicle>"#,
    )
    .unwrap();
    let map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&dir), load_shapes: true }).unwrap();
    let mut config = Config::load(&path).unwrap();
    let visible = |config: &Config| {
        let plan = Plan::new(&map, &path, config).unwrap();
        ["pipe", "lowerLink", "sign", "ladder"].map(|n| plan.visibility.get(&map.find_by_name(n).unwrap()).copied())
    };
    assert_eq!(visible(&config), [Some(false), Some(true), Some(true), Some(false)]);
    config.select(0, 1);
    assert_eq!(visible(&config)[2], Some(false));
}

/// FS25_Fendt700VarioSeries (Gen6): Das Typenschild wechselt über `offsetUV`, nicht über die Sichtbarkeit.
#[test]
fn engine_decal_moves_its_texture() {
    let xml = r#"<vehicle><motorConfigurations>
      <motorConfiguration><objectChange node="0>" shaderParameter="offsetUV" shaderParameterActive="0 0.16 0 0"/></motorConfiguration>
      <motorConfiguration><objectChange node="0>" shaderParameter="offsetUV" shaderParameterActive="0 -0.5 0 0"/></motorConfiguration></motorConfigurations></vehicle>"#;
    assert_eq!(value(&assembled("decal-0", xml, &[]), "offsetUV").as_deref(), Some("0 0.16 0 0"));
    assert_eq!(value(&assembled("decal-1", xml, &[(0, 1)]), "offsetUV").as_deref(), Some("0 -0.5 0 0"));
}

/// Verbindungsstück der Zwillingsräder: am inneren Rad, je Abstand und Breite eigene Shader-Werte.
#[test]
fn twin_wheels_are_joined_by_a_connector() {
    let dir = data_dir("twin-connector");
    let source = vehicle(&dir, "paint");
    std::fs::write(
        dir.join("wheel.xml"),
        r#"<wheel><default><physics width="0.508"/><tire filename="t.i3d" node="0"/><outerRim filename="r.i3d" node="0" widthAndDiam="20 38"/></default></wheel>"#,
    )
    .unwrap();
    std::fs::write(dir.join("dual.xml"), r#"<connector><file name="dual.i3d" leftNode="1|0" rightNode="1|1"/></connector>"#).unwrap();
    let xml = dir.join("vehicle.xml");
    let wheel = |left: bool, offset: &str| {
        format!(r#"<wheel filename="wheel.xml" isLeft="{left}"><physics driveNode="0>"/><additionalWheel offset="{offset}"><connector filename="dual.xml" scale="1 1.03 1.03"/></additionalWheel></wheel>"#)
    };
    std::fs::write(&xml, format!("<vehicle><wheels>{}{}</wheels></vehicle>", wheel(true, "0.254"), wheel(false, "0.127"))).unwrap();
    let map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&dir), load_shapes: true }).unwrap();
    let plan = Plan::new(&map, &xml, &Config::load(&xml).unwrap()).unwrap();
    let found: Vec<_> = plan.parts.iter().filter(|p| p.file.ends_with("dual.i3d")).collect();
    assert_eq!(found.iter().map(|p| p.node.as_deref().unwrap()).collect::<Vec<_>>(), ["1|0", "1|1"]);
    assert!(found.iter().all(|p| p.local.w_axis.x == 0.0 && (p.local.y_axis.y - 1.03).abs() < 1e-5));
    assert_ne!(found[0].look, found[1].look, "eigener Eintrag je Abstand");
    let finish = presets::Finish::of_slot(&found[0].paints, "rim_bolt_mat1", true).unwrap();
    let mut target = map.materials()[0].clone();
    target.custom_parameters.clear();
    let numbers = |name: &str| scene::math::parse_floats(&finish.on(&target).custom_parameters.iter().find(|p| p.0 == name).unwrap().1);
    let near = |a: Vec<f32>, b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
    assert!(near(numbers("connectorPos"), &[0.0, 20.0, 10.0, 20.0]) && near(numbers("widthAndDiam"), &[40.0, 38.0, 1.0]));
}

#[test]
fn every_color_group_offers_default_and_custom_colors() {
    let xml = r#"<vehicle><baseColorConfigurations><baseColorConfiguration materialTemplateName="GRILL"/><material materialSlotName="mainGrid_mat"/></baseColorConfigurations>
      <rimColorConfigurations useDefaultColors="true"/></vehicle>"#;
    let mut c = config(xml);
    assert_eq!(c.menu(menu::Section::Colors).len(), 2, "auch mit einer oder ganz ohne eigene Variante");
    assert_eq!(c.groups[0].labels.len(), 1 + colors::DEFAULTS.len() + 1);
    assert!(c.groups[0].labels[1].contains(colors::DEFAULTS[0]) && c.groups[1].nodes.is_empty());
    let before = c.clone();
    c.select_color(0, [0.25, 0.5, 0.0]);
    assert!(!c.same_choice(&before) && c.groups[0].selected == c.groups[0].custom_index());
    let library = presets::Library::load(&data_dir("custom-color"));
    assert_eq!(c.color_of(0, c.groups[0].selected, &library), [0.25, 0.5, 0.0]);
    assert!(c.select_color_name(0, "GRILL", &library) && c.groups[0].selected == 0);
    assert!(c.select_color_name(1, "RED", &library) && c.color_of(1, c.groups[1].selected, &library) == [0.6, 0.0, 0.0]);
    assert!(!c.select_color_name(1, "NOPE", &library));
    let dir = data_dir("custom-color-map");
    let source = vehicle(&dir, "mainGrid_mat");
    let path = dir.join("vehicle.xml");
    std::fs::write(&path, xml).unwrap();
    let mut c = Config::load(&path).unwrap();
    c.select_color(0, [0.25, 0.5, 0.0]);
    let mut map = MapDocument::open_with(&source, scene::OpenOptions { paths: PathConfig::with_data_dir(&dir), load_shapes: true }).unwrap();
    assemble(&mut map, &path, &c).unwrap();
    assert_eq!(value(&map, "colorScale").as_deref(), Some("0.25 0.5 0"));
    assert_eq!(detail(&map, "detailDiffuse").as_deref(), Some("$data/paint_diffuse.png"), "Lack wie bei den Standardfarben");
}

#[test]
#[ignore = "benötigt FS25"]
fn basegame_has_all_default_colors() {
    let library = presets::Library::load(&PathConfig::default().data_dir);
    let missing: Vec<_> = colors::DEFAULTS.iter().filter(|n| library.brand(n).is_none()).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// Jede Bereifung des Basegames mit Dimensionen muss wählbare Reifen liefern.
#[test]
#[ignore = "benötigt FS25"]
fn basegame_wheel_configurations_have_tires() {
    let data = PathConfig::default().data_dir;
    let catalog = Catalog::load(&data).unwrap();
    let mut dirs = vec![data.join("vehicles")];
    let (mut checked, mut missing) = (0, Vec::new());
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "xml") {
                continue;
            }
            let Ok(mut c) = Config::load(&path) else { continue };
            for g in (0..c.groups.len()).filter(|&g| c.groups[g].tag == "wheelConfiguration").collect::<Vec<_>>() {
                for i in 0..c.groups[g].labels.len() {
                    c.groups[g].selected = i;
                    let open = |w: &Vec<NodeId>| {
                        let has = |key| w.iter().any(|&n| c.xml.get_raw(n, key).is_some());
                        !has("filename") && has("dimensions")
                    };
                    if c.enabled(g) && c.wheels().unwrap().iter().any(open) {
                        checked += 1;
                        if c.tires(&catalog).is_empty() {
                            missing.push(format!("{} {}", path.file_name().unwrap().to_string_lossy(), c.groups[g].labels[i]));
                        }
                    }
                }
            }
        }
    }
    println!("{checked} Bereifungen geprüft");
    assert!(checked > 100 && missing.is_empty(), "{checked} geprüft, ohne Reifen: {missing:#?}");
}

/// Titel und Varianten heißen wie im Shop: Texte des Mods zuerst, dann die des Spiels, `params` eingesetzt.
#[test]
fn configurations_show_shop_names() {
    let dir = std::env::temp_dir().join(format!("betterge_config_names_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("i3d")).unwrap();
    let xml = dir.join("i3d/tractor.xml");
    let vehicle = r#"<vehicle>
        <design3Configurations title="$l10n_configuration_beaconLights">
            <design3Configuration name="$l10n_configuration_valueNo"/>
            <design3Configuration name="$l10n_info_tipSideLeft" price="180"/>
            <design3Configuration name="%s + %s" params="$l10n_info_tipSideLeft|LED" price="360"/>
            <design3Configuration name="$l10n_configuration_frontWeightX" params="800"/>
        </design3Configurations>
        <design4Configurations title="$l10n_configuration_spareWheel">
            <design4Configuration name="$l10n_configuration_valueLightBar"/>
            <design4Configuration/>
        </design4Configurations>
        <cropSensor><cropSensorConfigurations><cropSensorConfiguration/><cropSensorConfiguration/></cropSensorConfigurations></cropSensor>
        <interactiveControl><interactiveControlConfigurations><interactiveControlConfiguration/></interactiveControlConfigurations></interactiveControl>
        </vehicle>"#;
    std::fs::write(&xml, vehicle).unwrap();
    let inline = r#"<modDesc><l10n><text name="configuration_beaconLights"><de>Rundumleuchten</de><en> Beacon lights (mod) </en></text></l10n></modDesc>"#;
    let files = r#"<modDesc><l10n filenamePrefix="lang/l10n"/></modDesc>"#;
    std::fs::create_dir_all(dir.join("lang")).unwrap();
    std::fs::write(dir.join("lang/l10n_en.xml"), r#"<l10n><texts><text name="configuration_beaconLights" text="Beacon lights (mod)"/></texts></l10n>"#).unwrap();
    for desc in [inline, files] {
        std::fs::write(dir.join("modDesc.xml"), desc).unwrap();
        let c = Config::load(&xml).unwrap();
        let titles: Vec<_> = c.groups.iter().map(|g| g.label()).collect();
        assert_eq!(titles, ["Beacon lights (mod)", "Spare wheel", "Crop sensor", "Interactive control"]);
        assert_eq!(c.groups[0].labels, ["1. No", "2. Left · 180 €", "3. Left + LED · 360 €", "4. Front weight 800 kg"]);
        assert_eq!(c.groups[1].labels, ["1. Light bar", "2. Variant 2"]);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Kein Titel und keine Variante im Basegame zeigt einen Schlüssel, Platzhalter oder abgeleiteten Namen.
#[test]
#[ignore = "benötigt FS25"]
fn basegame_configurations_have_names() {
    let mut dirs = vec![PathConfig::default().data_dir.join("vehicles")];
    let (mut checked, mut missing) = (0, std::collections::BTreeSet::new());
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "xml") {
                let Ok(c) = Config::load(&path) else { continue };
                for g in &c.groups {
                    checked += 1;
                    let bad = |s: &String| s.contains("$l10n") || s.contains("%s");
                    missing.extend(g.labels.iter().cloned().chain([g.label()]).filter(bad));
                    let values = g.nodes.iter().flat_map(|&n| [c.xml.get(n, "name"), c.xml.get(n, "params")]).chain([c.xml.get(g.parent, "title")]);
                    for value in values.flatten() {
                        let keys = value.split('|').filter_map(|v| v.strip_prefix("$l10n_"));
                        missing.extend(keys.filter(|k| super::texts::game(k).is_none()).map(str::to_owned));
                    }
                }
            }
        }
    }
    assert!(checked > 100 && missing.is_empty(), "{checked} geprüft: {missing:#?}");
}
