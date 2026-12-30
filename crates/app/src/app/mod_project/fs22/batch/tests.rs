use super::*;
use crate::references::tests::temp_dir;

#[test]
#[ignore = "Lokale Radlader- und Werkzeugpakete"]
fn loader_lights_sounds_and_components() -> Result<()> {
    let paths = PathConfig::default();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let out = std::env::var_os("BETTERGE_IMPLEMENT_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("loader"));
    let mut failures = vec![];
    for model in ["schaeffer2033", "schaefferSWH_tools"] {
        let folder = format!("FS22_{model}_betterGE");
        let mut src = samples.join(&folder);
        if !src.exists() {
            src = PathBuf::from(std::env::var_os("USERPROFILE").unwrap())
                .join("Desktop")
                .join(folder);
        }
        let dest = out.join(format!("FS25_{model}"));
        let plan = Plan::scan(&src.join("modDesc.xml"))?;
        plan.write(&dest, &paths, &old_data(&paths), true)?;
        for (scene, entries) in &plan.jobs {
            let doc = read(&dest.join(scene))?;
            let map = scene::MapDocument::from_document(doc.clone(), None, paths.clone());
            for n in doc
                .iter_tag("Shape")
                .filter(|&n| doc.get_raw(n, "name") == Some("zGreiferCol"))
            {
                if doc.get_raw(n, "collisionMask").is_some()
                    || doc.get_raw(n, "collisionFilterGroup").is_none()
                {
                    failures.push("Collision");
                }
            }
            for entry in entries {
                let x = read(&dest.join(&entry.path))?;
                if x.write().contains("HONK_JD8400R") || x.write().contains("hydraulic_loop_01.ogg")
                {
                    failures.push("Sound");
                }
                for n in x.iter_tag("defaultLight") {
                    if let Some(link) = x.get_raw(n, "shaderNode") {
                        if doc.tag(placeable::resolve(&x, &map, link)?) != "Shape" {
                            failures.push("Light");
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

#[test]
#[ignore = "Lokale LS22-Testmods und Spielinstallationen"]
fn shared_decals_and_rotating_discs() -> Result<()> {
    let paths = PathConfig::default();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let out = std::env::var_os("BETTERGE_IMPLEMENT_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("implements"));
    let mut failures = Vec::new();
    for model in ["Stego_Pack", "meyerSauzahn5000"] {
        let desc = samples.join(format!("FS22_{model}_betterGE/modDesc.xml"));
        let dest = out.join(format!("FS25_{model}"));
        let plan = Plan::scan(&desc)?;
        plan.write(&dest, &paths, &old_data(&paths), true)?;
        for (scene, entries) in &plan.jobs {
            let doc = read(&dest.join(scene))?;
            for entry in entries {
                let xml = read(&dest.join(&entry.path))?;
                if model == "Stego_Pack" {
                    for n in doc.iter_tag("Shape").filter(|&n| {
                        doc.get_raw(n, "name")
                            .is_some_and(|v| v.ends_with("_saphir"))
                    }) {
                        let mat = doc
                            .iter_tag("Material")
                            .find(|&m| {
                                doc.get_raw(m, "materialId") == doc.get_raw(n, "materialIds")
                            })
                            .unwrap();
                        if doc.get_raw(mat, "customShaderVariation") != Some("vmaskUV2_normalUV3")
                            || doc
                                .children(mat)
                                .filter(|&c| doc.tag(c) == "Custommap")
                                .count()
                                < 3
                        {
                            failures.push("Saphir-Details");
                        }
                    }
                    if xml.write().contains("MEADOW_ROLLER_WORK") {
                        failures.push("Rollgeräusch");
                    }
                    if xml.iter_tag("configuration").any(|n| {
                        matches!(
                            xml.get_raw(n, "name"),
                            Some("baseMaterial" | "designMaterial")
                        )
                    }) {
                        failures.push("Konfigurationssatz");
                    }
                } else {
                    let discs = doc
                        .iter_tag("Material")
                        .filter(|&m| doc.get_raw(m, "customShaderVariation") == Some("uvTransform"))
                        .collect::<Vec<_>>();
                    assert_eq!(discs.len(), 2);
                    for mat in discs {
                        if !doc.children(mat).any(|n| {
                            doc.get_raw(n, "name") == Some("uvCenterSize")
                                && doc.get_raw(n, "value") == Some("0.5 -0.5 1 1")
                        }) {
                            failures.push("UV-Drehpunkt");
                        }
                    }
                    if xml.iter_tag("randomlyMovingPart").any(|n| {
                        xml.get_raw(n, "preset") != Some("CULTIVATOR")
                            || xml.get_raw(n, "speedScale") != Some("0.4")
                            || xml.get_raw(n, "rotMax") != Some("5")
                    }) {
                        failures.push("Federzinken");
                    }
                    if read(&dest.join("modDesc.xml"))?
                        .write()
                        .contains("\"configuration_tines\"")
                    {
                        failures.push("Sprachschlüssel");
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

#[test]
#[ignore = "Lokale Favorit- und Dutch-Shed-Packs"]
fn favorit_and_dutch() -> Result<()> {
    let paths = PathConfig::default();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let dir = std::env::var_os("BETTERGE_FAVORIT_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("favorit_dutch"));
    for model in ["DutchShedPack", "FendtFavoritSeries"] {
        let root = repo.join(format!("FS22_{model}_betterGE"));
        let plan = Plan::scan(&root.join("modDesc.xml"))?;
        assert!(
            plan.errors.is_empty() && plan.notes.is_empty(),
            "{}",
            plan.preview()
        );
        let dest = dir.join(format!("FS25_{model}"));
        plan.write(&dest, &paths, &old_data(&paths), true)?;
        if model == "DutchShedPack" {
            let xml = read(&dest.join("contractorshed/machineshed.xml"))?.write();
            assert!(xml.contains("attCottonLoadLoop_01.ogg"));
            assert!(xml.contains(r#"volumeScale="0.8""#));
            assert!(xml.contains(r#"outerRadius="25""#));
            assert!(!xml.contains("SHED_GREEN"));
            for scene in plan.jobs.keys() {
                let file = scene.with_extension("i3d.shapes");
                let old = shapes::ShapesFile::load(root.join(&file))?;
                let new = shapes::ShapesFile::load(dest.join(file))?;
                let doc = Document::load(root.join(scene))?;
                for n in doc
                    .iter_tag("Shape")
                    .filter(|&n| doc.get_raw(n, "occluder") == Some("true"))
                {
                    let id = doc.get_raw(n, "shapeId").unwrap().parse()?;
                    let (a, b) = (old.mesh(id).unwrap(), new.mesh(id).unwrap());
                    assert_eq!(a.positions, b.positions);
                    assert_eq!(a.indices_u32(), b.indices_u32());
                }
            }
        } else {
            let xml = read(&dest.join("favorit900.xml"))?.write();
            assert!(!xml.contains("0.086 0.01 0.016 1") && !xml.contains("walterscheid07.i3d"));
            for name in ["walterscheid06", "walterscheid07"] {
                assert!(dest.join(format!("shared/upperLinks/{name}.xml")).is_file());
            }
            let beacon = read(&dest.join("shared/beaconLights/beaconLightGyroA.xml"))?.write();
            assert!(beacon.contains("<variations>"));
            assert!(beacon.contains("0>0|0") || beacon.contains("0&gt;0|0"));
            let parts = shapes::ShapesFile::load(dest.join("shared/rims/rimsFavo.i3d.shapes"))?;
            for slot in [
                "rim_outer_mat",
                "rim_inner_mat",
                "hub_main_mat",
                "hub_bolt_mat",
            ] {
                assert!(
                    parts
                        .meshes()
                        .any(|m| m.material_slots.iter().flatten().any(|s| s == slot)),
                    "{slot}"
                );
            }
            assert!(xml.contains("<rimMaterial materialTemplateName=\"FENDT_RED1\""));
            for scene in [
                "favorit.i3d",
                "shared/beaconLights/beaconLightGyroA.i3d",
                "shared/rims/rimsFavo.i3d",
            ] {
                let doc = Document::load(dest.join(scene))?;
                let shader = doc
                    .iter_tag("File")
                    .find(|&n| {
                        doc.get_raw(n, "filename") == Some("$data/shaders/vehicleShader.xml")
                    })
                    .unwrap();
                for m in doc
                    .iter_tag("Material")
                    .filter(|&m| doc.get_raw(m, "customShaderId") == doc.get_raw(shader, "fileId"))
                {
                    let variation = doc.get_raw(m, "customShaderVariation").unwrap_or("");
                    assert!(
                        variation != "staticLight" && !variation.contains("colorMask"),
                        "{scene}: {variation}"
                    );
                }
            }
            let data = fs::read(dest.join("sounds/800900favorit_engine_outdoor_loop.gls"))?;
            assert!(u32::from_le_bytes(data[72..76].try_into().unwrap()) <= 524287);
        }
    }
    Ok(())
}

#[test]
#[ignore = "Lokales Bavarian Farm Pack und beide Spielinstallationen"]
fn bavarian_farm_pack() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/FS22_Bavarian_Farm_Pack_betterGE");
    let plan = Plan::scan(&root.join("modDesc.xml"))?;
    assert!(
        plan.errors.is_empty() && plan.notes.is_empty(),
        "{}",
        plan.preview()
    );
    assert_eq!(plan.jobs.len(), 16);
    assert_eq!(plan.jobs.values().map(Vec::len).sum::<usize>(), 17);
    let dir = std::env::var_os("BETTERGE_FARM_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("farm_pack"));
    let dest = dir.join("FS25_Bavarian_Farm_Pack");
    let paths = PathConfig::default();
    plan.write(&dest, &paths, &old_data(&paths), true)?;
    for (scene, entries) in &plan.jobs {
        let out = Document::load(dest.join(scene))?;
        assert!(
            !out.iter()
                .any(|n| out.get_raw(n, "collisionMask").is_some()),
            "{scene:?}"
        );
        for entry in entries {
            let xml = read(&dest.join(&entry.path))?.write();
            assert!(
                !xml.contains("trotation=")
                    && !xml.contains("<species>placeable</species>")
                    && !xml.contains("rotation=\"0 90\""),
                "{:?}",
                entry.path
            );
            if entry.class == "bunkerSilo" {
                assert_eq!(
                    out.iter()
                        .filter(
                            |&n| out.get_raw(n, "collisionFilterGroup") == Some("0x1024")
                                && out.get_raw(n, "trigger").is_none()
                        )
                        .count(),
                    2
                );
            }
        }
    }
    assert!(read(&dest.join("SCS_MISTHAUFEN_EXTENTION.xml"))?
        .write()
        .contains("placeable.manureHeap#needsBarn"));
    Ok(())
}

#[test]
#[ignore = "Lokales Lomma-Pack"]
fn lomma_configuration_matrix() -> Result<()> {
    let paths = PathConfig::default();
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/FS22_lommaZDK1802Pack_betterGE");
    let dir = std::env::var_os("BETTERGE_LOMMA_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("lomma_options"));
    let dest = dir.join("FS25_lommaZDK1802Pack");
    Plan::scan(&root.join("modDesc.xml"))?.write(&dest, &paths, &old_data(&paths), true)?;
    let xml = read(&dest.join("vehicles/zdk1802/lommaZDK1802.xml"))?;
    let options = |tag: &str| xml.iter_tag(tag).collect::<Vec<_>>();
    let designs = options("designConfiguration");
    let covers = options("coverConfiguration");
    let sets = options("configurationSet");
    assert_eq!((sets.len(), designs.len(), covers.len()), (5, 5, 3));
    let mut cases = 0;
    for (i, set) in sets.into_iter().enumerate() {
        let index = |name: &str| {
            xml.children(set)
                .find(|&n| xml.get_raw(n, "name") == Some(name))
                .map(|n| xml.get_raw(n, "index").unwrap().parse::<usize>().unwrap() - 1)
        };
        assert_eq!(index("design"), Some(i));
        let bale = i == 4;
        assert_eq!(index("cover"), bale.then_some(0));
        for (j, &cover) in covers.iter().enumerate().take(if bale { 1 } else { 3 }) {
            let mut state = BTreeMap::new();
            for opt in [
                designs[i],
                cover,
                options("vehicleTypeConfiguration")[index("vehicleType").unwrap()],
                options("trailerConfiguration")[index("trailer").unwrap()],
                options("fillVolumeConfiguration")[index("fillVolume").unwrap()],
            ] {
                for n in xml.children(opt).filter(|&n| xml.tag(n) == "objectChange") {
                    for (key, value) in xml.attrs(n) {
                        if key.ends_with("Active") {
                            let k = (xml.get_raw(n, "node").unwrap(), key);
                            assert!(state.insert(k, value).is_none(), "Doppelte Steuerung {k:?}");
                        }
                    }
                }
            }
            for (node, on) in [
                ("coverConfig", j == 2),
                ("coverConfigBackDoor", j == 2),
                ("platformConfig", j > 0),
                ("augerWagon", i == 2 || i == 3),
                ("body800CoverConfig", i % 2 == 1),
                ("body600CoverConfig", i % 2 == 0),
                ("doorLeft", !bale),
            ] {
                assert_eq!(
                    state[&(node, "visibilityActive")],
                    if on { "true" } else { "false" },
                    "{i}/{j}: {node}"
                );
            }
            assert_eq!(
                state[&("coverRack", "translationActive")],
                if i % 2 == 0 {
                    "0 1.601 2.311"
                } else {
                    "0 1.806 2.311"
                }
            );
            assert_eq!(
                state[&("colCoverRackFront", "compoundChildActive")],
                if j == 2 { "true" } else { "false" }
            );
            cases += 1;
            assert_eq!(
                state[&("trailerAttacherJoint", "rotationActive")],
                if matches!(i, 2 | 3) {
                    "0 -90 0"
                } else {
                    "0 90 0"
                }
            );
        }
    }
    assert_eq!(cases, 13);
    Ok(())
}

#[test]
#[ignore = "Lokale FS22-Mods und Spielinstallationen"]
fn lomma_and_deutz() -> Result<()> {
    let paths = PathConfig::default();
    let dir = std::env::var_os("BETTERGE_VEHICLE_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("vehicle_mods"));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    for model in ["lommaZDK1802Pack", "deutzAgroStar661"] {
        let name = format!("FS22_{model}_betterGE");
        let root = if repo.join(&name).is_dir() {
            repo.join(&name)
        } else {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap())
                .join("Desktop")
                .join(&name)
        };
        let dest = dir.join(format!("FS25_{model}"));
        let plan = Plan::scan(&root.join("modDesc.xml"))?;
        plan.write(&dest, &paths, &old_data(&paths), true)?;
        if model.starts_with("lomma") {
            for file in super::super::super::files(&dest.join("shared/wheels"), "xml")? {
                let wheel = read(&file)?;
                let tire = wheel.iter_tag("tire").next().unwrap();
                let path = wheel.get_raw(tire, "filename").unwrap();
                assert!(paths.resolve(&dest, path).is_file(), "{path}");
                assert!(wheel.write().contains("shared/wheels/lommaRims.i3d"));
            }
            for f in super::super::super::files(&dest.join("shared"), "i3d")? {
                let scene = Document::load(f)?;
                assert!(!scene
                    .write()
                    .contains("customShaderVariation=\"staticLight\""));
                assert!(!scene
                    .write()
                    .contains("customShaderVariation=\"colorMask\""));
            }
        } else {
            let sounds = read(&dest.join("sounds/deutz_agrostar_661_sounds.xml"))?;
            assert!(sounds.write().contains("waterSplash01"));
            let air = sounds.iter_tag("compressedAir").next().unwrap();
            assert_eq!(sounds.get_raw(air, "template"), Some("compressedAir"));
            assert!(sounds.get_raw(air, "file").is_none());
            let scene = Document::load(dest.join("deutzAgroStar661.i3d"))?;
            assert!(!scene.write().contains("collisionMask=\"2105410\""));
            assert!(scene.write().contains("staticLight_vertex"));
            let dash = scene
                .iter_tag("Shape")
                .find(|&n| scene.get_raw(n, "name") == Some("dashboard"))
                .unwrap();
            let mat = scene
                .iter_tag("Material")
                .find(|&m| scene.get_raw(m, "materialId") == scene.get_raw(dash, "materialIds"))
                .unwrap();
            assert!(scene
                .children(mat)
                .any(|n| scene.get_raw(n, "name") == Some("lightControl")));
        }
        for e in plan.jobs.values().flatten() {
            let xml = read(&dest.join(&e.path))?.write();
            for key in [
                "LOMMA_RED",
                "LOMMA_GREEN",
                "<baseMaterial>",
                "ATTACH_01",
                "hydraulicLayerTone",
                "- - 0",
                "walterscheid02.i3d",
            ] {
                assert!(!xml.contains(key), "{model}: {key}");
            }
        }
    }
    Ok(())
}

#[test]
fn vehicle_xml_without_material_conversion() -> Result<()> {
    let dir = temp_dir("vehicle_config");
    let old = dir.join("old");
    let mut paths = PathConfig::default();
    paths.data_dir = dir.join("new");
    fs::create_dir_all(&old)?;
    fs::create_dir_all(&paths.data_dir)?;
    fs::write(old.join("a&b.dds"), b"icon")?;
    fs::write(paths.data_dir.join("effect.dds"), b"new")?;
    let scene = Document::parse("<i3D><Scene/></i3D>")?;
    let mut xml = Document::parse(
        r#"<vehicle><storeData><image>$data/a&amp;b.png</image></storeData>
        <motionPathEffect textureFilename="$data/effect.dds"/>
        <powerTakeOffs><input color="BLACK" materialTemplateName="RED"/></powerTakeOffs>
        <sound template="defaultHydraulicSound"/><work template="FORAGE_WAGON_01"/>
        <actionSound template="hydraulicLayerTone"/><sound template="keep"/>
        </vehicle>"#,
    )?;
    let mut extras = BTreeMap::new();
    vehicle_xml::prepare(&mut xml, &scene, &paths, &old, &mut extras, &mut vec![])?;
    assert_eq!(extras.len(), 1);
    assert_eq!(
        extras[Path::new("extraTextures/a&b.dds")],
        old.join("a&b.dds")
    );
    let result = xml.write();
    assert!(result.contains("<image>extraTextures/a&amp;b.dds</image>"));
    assert!(result.contains("$data/effect.dds"));
    assert!(result.contains(r#"<input materialTemplateName="RED"/>"#));
    for template in ["hydraulicOpen02", "hydraulicClose01", "tractorPTO", "keep"] {
        assert!(result.contains(&format!("template=\"{template}\"")));
    }
    Ok(())
}

#[test]
fn mixer_masks_require_solid_compound_children() -> Result<()> {
    let source = r#"<i3D><Scene>
        <Shape compoundChild="true" collisionMask="8450"/>
        <Shape compoundChild="true" collisionMask="8396802"/>
        <Shape compoundChild="true" collisionMask="25178370"/>
        <Shape compoundChild="true" trigger="true" collisionMask="8450"/>
        <Shape collisionMask="8396802"/>
    </Scene></i3D>"#;
    // Vehicles also stand on such parts (MeProZet PN100), only the others need the mixer.
    for (mixer, expected) in [(true, 3), (false, 1)] {
        let mut doc = Document::parse(source)?;
        vehicle::filters(&mut doc, true, mixer, &mut vec![])?;
        assert_eq!(doc.write().matches("collisionFilterMask=\"0xfe3ffb83\"").count(), expected);
        assert_eq!(doc.write().matches("collisionMask=").count(), 5 - expected);
    }
    Ok(())
}

#[test]
fn expanded_sample_texture_extension() -> Result<()> {
    let root = temp_dir("truncated_dds").canonicalize()?;
    fs::write(root.join("normal.dds"), b"DDS ")?;
    for (tag, repair) in [("Normalmap", true), ("ReferenceNode", false)] {
        let mut scene = Document::parse(&format!(r#"<i3D><Files><File fileId="75" filename="normal.d"/></Files><{tag} fileId="75"/></i3D>"#))?;
        let result = resources(&mut scene, &root, &root, &root, &root);
        assert_eq!(result.is_ok(), repair, "{tag}");
        assert_eq!(scene.write().contains("normal.dds"), repair);
    }
    Ok(())
}

#[test]
fn expanded_sample_sounds_and_categories() -> Result<()> {
    let scene = Document::parse("<i3D><Scene/></i3D>")?;
    for (kind, section, expected) in [
        ("mixerWagon", "", "forageMixers"),
        ("drivableMixerWagon", "", "forageMixers"),
        ("custom", "<strawBlower/>", "strawBlowers"),
        ("custom", "", "animals"),
    ] {
        let mut doc = Document::parse(&format!(r#"<vehicle type="{kind}"><storeData><category>animals</category></storeData>{section}
            <sounds><turn template="DEFAULT_PLOW_TURN"/><work template="DEFAULT_PLOW_WORK"/>
            <start template="BALE_WRAPPING_START"/><stop template="SILAGE_MIX_STOP_01"/></sounds></vehicle>"#))?;
        vehicle_xml::prepare(&mut doc, &scene, &PathConfig::default(), Path::new(""), &mut BTreeMap::new(), &mut vec![])?;
        for value in [expected, "defaultPlowTurn", "defaultPlowWork", "baleWrappingStart01", "silageMixStop01"] {
            assert!(doc.write().contains(value), "{}", doc.write());
        }
    }
    Ok(())
}

#[test]
fn spare_wheel_in_xml_folder() -> Result<()> {
    let dir = temp_dir("spare_wheel");
    let root = dir.join("FS22_Wheels");
    let data = dir.join("game/data");
    let tires = data.join("shared/wheels/tires/trelleborg/TM600");
    fs::create_dir_all(&tires)?;
    fs::create_dir_all(root.join("xml"))?;
    fs::write(
        root.join("modDesc.xml"),
        r#"<modDesc descVersion="75"><storeItems><storeItem xmlFilename="vehicle.xml"/></storeItems></modDesc>"#,
    )?;
    fs::write(
        root.join("vehicle.xml"),
        r#"<vehicle type="trailer"><base><filename>trailer.i3d</filename></base></vehicle>"#,
    )?;
    fs::write(root.join("trailer.i3d"), "<i3D><Scene/></i3D>")?;
    let file = "xml/520_85R38.xml";
    fs::write(
        root.join(file),
        r#"<wheel><default><tire filename="$data/shared/wheels/tires/trelleborg/TM600/R38_TM600.i3d" nodeLeft="7|0" nodeRight="7|0" isCareWheel="true"/><outerRim widthAndDiam="16 38"/></default></wheel>"#,
    )?;
    fs::write(tires.join("520_85R38.i3d"), "<i3D><Scene/></i3D>")?;
    fs::write(
        tires.join("520_85R38.xml"),
        r#"<wheel><default><tire filename="$data/shared/wheels/tires/trelleborg/TM600/520_85R38.i3d" nodeLeft="0|0" nodeRight="0|0"/><outerRim widthAndDiam="18 38"/></default></wheel>"#,
    )?;
    let dest = dir.join("FS25_Wheels");
    Plan::scan(&root.join("modDesc.xml"))?.write(
        &dest,
        &PathConfig::with_data_dir(&data),
        &dir.join("old/data"),
        true,
    )?;
    let result = read(&dest.join(file))?.write();
    for expected in [
        "520_85R38.i3d",
        "nodeLeft=\"0|0\"",
        "nodeRight=\"0|0\"",
        "16 38",
        "<default isCareWheel=\"true\"",
    ] {
        assert!(result.contains(expected), "{result}");
    }
    Ok(())
}

#[test]
fn mixed_pack_shares_scenes_and_logs() -> Result<()> {
    let dir = temp_dir("mixed_pack");
    let root = dir.join("FS22_Mixed");
    fs::create_dir(&root)?;
    fs::write(
        root.join("modDesc.xml"),
        r#"<modDesc descVersion="75"><maps><map configFilename="map.xml"/></maps><storeItems><storeItem xmlFilename="one.xml"/><storeItem xmlFilename="two.xml"/></storeItems></modDesc>"#,
    )?;
    fs::write(
        root.join("map.xml"),
        "<map><filename>map.i3d</filename></map>",
    )?;
    for file in ["map", "trailer", "shed"] {
        fs::write(root.join(format!("{file}.i3d")), "<i3D><Scene/></i3D>")?;
    }
    fs::write(
        root.join("one.xml"),
        r#"<vehicle type="trailer"><base><filename>trailer.i3d</filename></base></vehicle>"#,
    )?;
    fs::write(
        root.join("two.xml"),
        r#"<vehicle type="trailer"><parentFile xmlFilename="one.xml"/></vehicle>"#,
    )?;
    fs::write(
        root.join("shed.xml"),
        r#"<placeable type="simplePlaceable"><base><filename>shed.i3d</filename></base></placeable>"#,
    )?;
    let plan = Plan::scan(&root.join("modDesc.xml"))?;
    assert_eq!(plan.jobs.len(), 3);
    assert_eq!(plan.jobs[Path::new("trailer.i3d")].len(), 2);
    let dest = dir.join("FS25_Mixed");
    let log = plan.write(&dest, &Default::default(), &dir.join("old/data"), true)?;
    assert!(log.contains("3 scenes written"));
    assert!(dest.with_extension("conversion.log").is_file());
    assert!(!dest.join("conversion.log").exists());
    Ok(())
}

#[test]
#[ignore = "Lokale FS22-/FS25-Installation"]
fn basegame_vehicle_decals() -> Result<()> {
    let paths = PathConfig::default();
    let mut details = vehicle::Details::default();
    for (brand, model) in [
        ("fendt", "vario700"),
        ("farmtech", "variofex750"),
        ("duevelsdorf", "meadowRollerVario"),
    ] {
        let file = old_data(&paths).join(format!("vehicles/{brand}/{model}/{model}.i3d"));
        let mut scene = Document::load(&file)?;
        let decals = scene
            .iter_tag("Material")
            .filter(|&m| {
                matches!(
                    scene.get_raw(m, "customShaderVariation"),
                    Some("Decal" | "Decal_normalThirdUV")
                )
            })
            .map(|m| {
                (
                    m,
                    scene
                        .get_raw(scene.find(m, "Texture").unwrap(), "fileId")
                        .unwrap()
                        .to_owned(),
                )
            })
            .collect::<Vec<_>>();
        assert!(!decals.is_empty());
        let mut log = vec![];
        vehicle::materials(
            &mut scene,
            &file.with_extension("i3d.shapes"),
            &paths.data_dir,
            &mut details,
            &mut vehicle::Slots::default(),
            false,
            &mut log,
        )?;
        for (m, base) in decals {
            assert_eq!(
                scene.get_raw(scene.find(m, "Texture").unwrap(), "fileId"),
                Some(base.as_str())
            );
            for key in ["detailDiffuse", "detailNormal", "detailSpecular"] {
                assert!(
                    scene
                        .children(m)
                        .any(|n| scene.tag(n) == "Custommap"
                            && scene.get_raw(n, "name") == Some(key)),
                    "{model} {key}"
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "Lokale Mods und FS22-/FS25-Installation"]
fn material_packs() -> Result<()> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = temp_dir("materials_pack");
    let paths = PathConfig::default();
    for (pack, count) in [("largeCowshed3_3", 1), ("PoettingerJumboPack", 4)] {
        let archive = dir.join(format!("FS22_{pack}.zip"));
        fs::copy(
            repo.join("samples").join(archive.file_name().unwrap()),
            &archive,
        )?;
        let desc = super::super::super::extract(&archive, &paths)?;
        let plan = Plan::scan(&desc)?;
        assert_eq!(plan.jobs.len(), count);
        let dest = std::env::var_os("BETTERGE_PACK_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.clone())
            .join(format!("FS25_{pack}_Test"));
        let report = plan.write(&dest, &paths, &old_data(&paths), true)?;
        assert!(report.contains("Vehicle shader"));
        for (scene, entries) in &plan.jobs {
            let file = dest.join(scene);
            let out = Document::load(&file)?;
            let files = out
                .iter_tag("File")
                .map(|n| {
                    (
                        out.get_raw(n, "fileId").unwrap(),
                        out.get_raw(n, "filename").unwrap(),
                    )
                })
                .collect::<BTreeMap<_, _>>();
            for m in out.iter_tag("Material") {
                let Some(shader) = out.get_raw(m, "customShaderId") else {
                    continue;
                };
                if !files[shader].ends_with("/vehicleShader.xml") {
                    continue;
                }
                for key in ["detailDiffuse", "detailNormal", "detailSpecular"] {
                    let maps = out
                        .children(m)
                        .filter(|&n| {
                            out.tag(n) == "Custommap" && out.get_raw(n, "name") == Some(key)
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        maps.len(),
                        1,
                        "{scene:?} {:?} {key}",
                        out.get_raw(m, "name")
                    );
                    let path = files[out.get_raw(maps[0], "fileId").unwrap()];
                    assert!(path.starts_with("$data/shared/detailLibrary/"), "{path}");
                    if out.get_raw(m, "name") == Some("JumboDecal_mat") {
                        assert!(path.contains("/calibratedPaint_"));
                        let base = out.find(m, "Texture").unwrap();
                        assert!(files[out.get_raw(base, "fileId").unwrap()]
                            .ends_with("JumboDecals.dds"));
                    }
                }
            }
            let binary = file.with_extension("i3d.shapes");
            let shapes = shapes::ShapesFile::load(&binary)?;
            assert_eq!(shapes.version, 10);
            let original = shapes::ShapesFile::load(
                desc.parent()
                    .unwrap()
                    .join(scene)
                    .with_extension("i3d.shapes"),
            )?;
            let mut slots = BTreeSet::new();
            for mesh in shapes.meshes() {
                let old = original.mesh(mesh.id).unwrap();
                assert_eq!(mesh.indices.len(), old.indices.len());
                let names = mesh.material_slots.as_ref().unwrap();
                if names.iter().all(|n| n.is_empty()) {
                    continue;
                }
                assert_eq!(names.len(), mesh.subsets.len());
                slots.extend(names.iter().cloned());
                if let Some(uv) = &mesh.uvs[0] {
                    assert!(uv.iter().all(|p| p[1] <= 0.));
                }
                // Reindexing must keep every triangle with all vertex attributes.
                let shift = old.uvs[0]
                    .iter()
                    .flatten()
                    .map(|p| p[1])
                    .fold(0.0f32, f32::max)
                    .ceil();
                assert!(
                    triangles(old, shift) == triangles(mesh, 0.),
                    "Attribute in Shape {} verändert",
                    mesh.id
                );
                assert_eq!(old.attachments(), mesh.attachments());
            }
            for n in out.iter_tag("Shape") {
                if let Some(id) = out.get_raw(n, "shapeId").and_then(|v| v.parse().ok()) {
                    if let Some(mesh) = shapes.mesh(id) {
                        if let Some(ids) = out.get_raw(n, "materialIds") {
                            assert_eq!(
                                mesh.subsets.len(),
                                i3dxml::id_list(ids).count(),
                                "shape {id}"
                            );
                        }
                    }
                }
            }
            if entries[0].kind == Kind::Vehicle {
                let config = read(&dest.join(&entries[0].path))?;
                let names = config
                    .iter_tag("material")
                    .filter_map(|m| config.get_raw(m, "materialSlotName"))
                    .collect::<Vec<_>>();
                assert!(!names.is_empty());
                assert!(names.iter().all(|s| slots.contains(*s)));
                assert!(!config.write().contains("colorMat"));
                let xml = config.write();
                for file in [
                    "pickupEffectArray.dds",
                    "liftupEffectArray.dds",
                    "store_jumbo10020Tridem.dds",
                ] {
                    if file.starts_with("store_") && !scene.to_string_lossy().contains("10020") {
                        continue;
                    }
                    let path = format!("extraTextures/vehicles/poettinger/jumbo10020Tridem/{file}");
                    assert!(xml.contains(&path) && dest.join(&path).is_file(), "{path}");
                }
                for obsolete in [
                    "defaultHydraulicSound",
                    "hydraulicLayerTone",
                    "FORAGE_WAGON_01",
                    "scrollPosition",
                    "decalColor=",
                ] {
                    assert!(!xml.contains(obsolete), "{obsolete}");
                }
                assert!(xml.contains("decalMaterialTemplateName=\"WALTERSCHEID_YELLOW1\""));
                assert_eq!(xml.matches("shaderParameterName=\"scrollPos\"").count(), 2);
                for light in config.iter_tag("sharedLight") {
                    let link = config.get_raw(light, "linkNode").unwrap();
                    assert!(!out.iter().any(|n| out.get_raw(n, "name") == Some(link)
                        && out.get_raw(n, "visibility") == Some("false")));
                }
            }
            scene::MapDocument::open(file)?;
        }
    }
    Ok(())
}
fn triangles(mesh: &shapes::Mesh, shift: f32) -> Vec<[u64; 3]> {
    use std::hash::{Hash, Hasher};
    let vertices = (0..mesh.positions.len())
        .map(|i| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            mesh.positions[i].map(f32::to_bits).hash(&mut h);
            if let Some(v) = &mesh.normals {
                v[i].map(f32::to_bits).hash(&mut h);
            }
            if let Some(v) = &mesh.tangents {
                v[i].map(f32::to_bits).hash(&mut h);
            }
            if let Some(v) = &mesh.colors {
                v[i].map(f32::to_bits).hash(&mut h);
            }
            if let Some(v) = &mesh.generic {
                v[i].to_bits().hash(&mut h);
            }
            for (set, v) in mesh.uvs.iter().enumerate() {
                if let Some(v) = v {
                    let [u, y] = v[i];
                    [u, if set == 0 { y - shift } else { y }]
                        .map(f32::to_bits)
                        .hash(&mut h);
                }
            }
            match &mesh.skin {
                Some(shapes::Skin::Weighted {
                    weights,
                    bone_indices,
                }) => {
                    weights[i].map(f32::to_bits).hash(&mut h);
                    bone_indices[i].hash(&mut h);
                }
                Some(shapes::Skin::SingleBlend(bones)) => bones[i].hash(&mut h),
                None => {}
            }
            h.finish()
        })
        .collect::<Vec<_>>();
    let mut tris = mesh
        .indices_u32()
        .chunks_exact(3)
        .map(|t| [t[0], t[1], t[2]].map(|i| vertices[i as usize]))
        .collect::<Vec<_>>();
    tris.sort_unstable();
    tris
}

#[test]
#[ignore = "Lokale LS22-Fahrzeuge und LS25-Daten"]
fn jaguar_and_favorit_conversion() -> Result<()> {
    let paths = PathConfig::default();
    for model in ["ClaasJaguar810", "FendtFavoritSeries"] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../samples/FS22_{model}_betterGE"));
        let dest = std::env::var_os("BETTERGE_CORPUS_OUTPUT").map_or_else(
            || temp_dir(model).join("converted"),
            |dir| PathBuf::from(dir).join(format!("FS25_{model}")),
        );
        let plan = Plan::scan(&root.join("modDesc.xml"))?;
        plan.write(&dest, &paths, &old_data(&paths), true)?;
        let claas = model.starts_with("Claas");
        let base = if claas { "jaguar810" } else { "favorit" };
        let scene = read(&dest.join(format!("{base}.i3d")))?;
        let map = scene::MapDocument::from_document(scene.clone(), None, paths.clone());
        let nodes = scene
            .iter_tag("Shape")
            .filter(|&n| scene.get_raw(n, "name") == Some("exactFillRootNodeFuel"))
            .collect::<Vec<_>>();
        assert_eq!(nodes.len(), 1);
        let id = scene.get_raw(nodes[0], "shapeId").unwrap().parse()?;
        let shapes = shapes::ShapesFile::load(dest.join(format!("{base}.i3d.shapes")))?;
        assert!(shapes
            .mesh(id)
            .unwrap()
            .attachments()
            .iter()
            .any(|a| a.flags == scene::cooking::ATTACHMENT_CM));
        let config = read(&dest.join(if claas {
            "jaguar810.xml"
        } else {
            "favorit900.xml"
        }))?;
        for unit in config
            .iter_tag("fillUnit")
            .filter(|&n| config.get_raw(n, "fillTypes") == Some("diesel"))
        {
            let point = config.find(unit, "exactFillRootNode").unwrap();
            assert_eq!(
                placeable::resolve(&config, &map, &config.get(point, "node").unwrap())?,
                nodes[0]
            );
        }
        if claas {
            let pickup = read(&dest.join("pu300hd.xml"))?;
            let cutter = pickup.iter_tag("cutter").next().unwrap();
            assert_eq!(
                pickup.get_raw(cutter, "fillTypeConverter"),
                Some("PICKUPHEADER_GRASS")
            );
            assert!(pickup.get_raw(cutter, "useWindrowed").is_none());
            let trailer = scene
                .iter_tag("Shape")
                .find(|&n| scene.get_raw(n, "name") == Some("trailerTrigger"))
                .unwrap();
            assert_eq!(
                scene.get_raw(trailer, "collisionFilterMask"),
                Some("0x40000000")
            );
            assert!(!config.write().contains("CABLE_BOUNDLE"));
            assert!(!config.write().contains("params=\"300\""));
            for file in ["RU600.i3d", "pu300hd.i3d", "jaguar810.i3d"] {
                let scene = read(&dest.join(file))?;
                for n in scene
                    .iter()
                    .filter(|&n| scene.get_raw(n, "dynamic") == Some("true"))
                {
                    for key in ["collisionFilterGroup", "collisionFilterMask"] {
                        assert_ne!(
                            u32::from_str_radix(
                                scene
                                    .get_raw(n, key)
                                    .unwrap_or("0")
                                    .trim_start_matches("0x"),
                                16
                            )? & 0x10000,
                            0,
                            "{file} {key}"
                        );
                    }
                }
                assert!(!scene.write().contains(" collisionMask="));
            }
            let xml = read(&dest.join("jaguar810.xml"))?.write();
            assert!(xml.contains("forageHarvesterNewHollandToolStart"));
            assert!(!xml.contains("-50 - -"));
            assert!(xml.contains("<exactFillRootNode "));
            assert!(!read(&dest.join("sounds/800_sounds.xml"))?
                .write()
                .contains("\"transmissionHarvester\""));
        } else {
            for file in ["favorit800.xml", "favorit800old.xml", "favorit900.xml"] {
                let xml = read(&dest.join(file))?.write();
                assert!(!xml.contains("<armLeft "));
                assert!(xml.contains("<exactFillRootNode "));
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "Lokale LS22-ZIPs aus samples/to_convert"]
fn conversion_corpus() -> Result<()> {
    let paths = PathConfig::default();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/to_convert");
    let output = std::env::var_os("BETTERGE_CORPUS_OUTPUT").map(PathBuf::from);
    let mut failures = Vec::new();
    let mut count = 0;
    for file in fs::read_dir(repo)? {
        let zip = file?.path();
        if zip.extension().and_then(|v| v.to_str()) != Some("zip") {
            continue;
        }
        count += 1;
        let dir = temp_dir("corpus");
        let archive = dir.join(zip.file_name().unwrap());
        fs::copy(&zip, &archive)?;
        let result = (|| -> Result<()> {
            let desc = super::super::super::extract(&archive, &paths)?;
            let plan = Plan::scan(&desc)?;
            let dest = output.as_ref().map_or_else(
                || dir.join("converted"),
                |out| out.join(suggested_name(zip.file_stem().unwrap().to_str().unwrap())),
            );
            let report = plan.write(&dest, &paths, &old_data(&paths), true)?;
            println!("{}: {} scenes", zip.display(), plan.jobs.len());
            for line in report.lines().filter(|l| {
                l.contains("unchanged")
                    || l.contains("Mask")
                    || l.contains("Lua-")
                    || l.contains("external template")
            }) {
                println!("{line}");
            }
            if plan.jobs.is_empty() || plan.notes.iter().any(|n| n.starts_with("Unver")) {
                return Err("Keine Szene konvertiert".into());
            }
            for (scene, entries) in &plan.jobs {
                let doc = read(&dest.join(scene))?;
                if doc
                    .iter()
                    .any(|n| doc.get_raw(n, "collisionMask").is_some())
                {
                    return Err(format!("Alte Kollision in {}", scene.display()).into());
                }
                for entry in entries {
                    let config = read(&dest.join(&entry.path))?;
                    let map = scene::MapDocument::from_document(doc.clone(), None, paths.clone());
                    for n in config
                        .iter_tag("sharedLight")
                        .chain(config.iter_tag("dynamicallyLoadedPart"))
                    {
                        if let Some(node) = config
                            .get_raw(n, "linkNode")
                            .and_then(|link| placeable::resolve(&config, &map, link).ok())
                        {
                            if doc.get_raw(node, "referenceId").is_some()
                                && doc.get_raw(node, "referenceRuntimeLoaded") != Some("false")
                                || doc.children(node).any(|k| {
                                    doc.tag(k) == "ReferenceNode"
                                        && doc.get_raw(k, "name") == Some("reflector")
                                })
                            {
                                return Err(format!(
                                    "Doppelte Referenz in {}",
                                    entry.path.display()
                                )
                                .into());
                            }
                        }
                    }
                    for n in config.iter_tag("material") {
                        if let Some(source) = config.get_raw(n, "sourceMaterialSlotName") {
                            let shapes = shapes::ShapesFile::load(
                                dest.join(scene.with_extension("i3d.shapes")),
                            )?;
                            for slot in [source, config.get_raw(n, "materialSlotName").unwrap()] {
                                if !shapes
                                    .meshes()
                                    .any(|m| m.material_slots.iter().flatten().any(|v| v == slot))
                                {
                                    return Err(
                                        format!("Fehlender binärer Materialslot {slot}").into()
                                    );
                                }
                            }
                        }
                        if config.get_raw(n, "materialTemplateName") == Some("HOLARAS_RED")
                            || config.get_raw(n, "refNode").is_some()
                        {
                            return Err(
                                format!("Altes Material in {}", entry.path.display()).into()
                            );
                        }
                    }
                }
            }
            for file in super::super::super::files(&dest, "xml")? {
                let doc = read(&file)?;
                if doc.tag(doc.root()) == "light"
                    && doc.write().contains("sideMarker06Orange.i3d")
                    && doc
                        .iter_tag("defaultLight")
                        .any(|n| doc.get_raw(n, "node") == Some("0|0"))
                {
                    return Err("Ungültiger statischer Lichtknoten".into());
                }
                if doc.tag(doc.root()) == "powerTakeOff" {
                    let start = doc.find(doc.root(), "startNode").unwrap();
                    if doc
                        .get_raw(start, "node")
                        .unwrap()
                        .chars()
                        .all(|c| c.is_ascii_digit())
                    {
                        return Err(format!("Legacy PTO in {}", file.display()).into());
                    }
                }
                for n in doc.iter_tag("tire") {
                    if let Some(path) = doc
                        .get_raw(n, "filename")
                        .and_then(|v| v.strip_prefix("$data/"))
                    {
                        if !paths.data_dir.join(path).is_file() {
                            return Err(format!(
                                "Fehlendes Reifenmodell {path} in {}",
                                file.display()
                            )
                            .into());
                        }
                    }
                }
            }
            for lua in super::super::super::files(desc.parent().unwrap(), "lua")? {
                assert_eq!(
                    fs::read(&lua)?,
                    fs::read(dest.join(lua.strip_prefix(desc.parent().unwrap())?))?
                );
            }
            Ok(())
        })();
        if let Err(e) = result {
            failures.push(format!(
                "{}: {}",
                zip.display(),
                e.to_string().lines().last().unwrap_or("")
            ));
        }
        fs::remove_dir_all(dir)?;
    }
    assert!(
        count > 0 && failures.is_empty(),
        "{count} ZIPs: {failures:#?}"
    );
    Ok(())
}

#[test]
fn missing_sound_uses_matching_event_only() -> Result<()> {
    let root = temp_dir("sound_templates");
    fs::create_dir_all(root.join("sounds"))?;
    fs::write(
        root.join("sounds/soundTemplates.xml"),
        r#"<templates><template name="compressedAir"/></templates>"#,
    )?;
    fs::write(root.join("sounds/valid.ogg"), b"")?;
    let mut xml = Document::parse(
        r#"<sounds><compressedAir file="$data/sounds/missing.wav"/><compressedAir file="$data/sounds/valid.wav"/><other file="$data/sounds/missing.wav"/></sounds>"#,
    )?;
    let mut log = vec![];
    let paths = PathConfig::with_data_dir(&root);
    Resolver::new(&paths, &root.join("old"), &root, None, Choice::Substitute)
        .apply(&mut xml, &mut log)?;
    assert_eq!(log.len(), 2);
    assert!(log[0].starts_with("Error") && log[0].contains("compressedAir"));
    assert!(log[1].contains("no replacement"));
    let mut air = xml.iter_tag("compressedAir");
    let first = air.next().unwrap();
    assert_eq!(xml.get_raw(first, "template"), Some("compressedAir"));
    assert!(xml.get_raw(first, "file").is_none());
    assert_eq!(
        xml.get_raw(air.next().unwrap(), "file"),
        Some("$data/sounds/valid.wav")
    );
    assert!(xml
        .get_raw(xml.iter_tag("other").next().unwrap(), "file")
        .is_some());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn production_bales_and_shared_sound_aliases() -> Result<()> {
    let paths = PathConfig::default();
    let scene = Document::parse(
        r#"<i3D><Scene><TransformGroup nodeId="1"><Shape name="bale" nodeId="2"/></TransformGroup></Scene></i3D>"#,
    )?;
    let mut xml = Document::parse(
        r#"<placeable type="productionPoint"><productionPoint><sellingStation>
        <unloadTrigger fillTypes="SILAGE"><baleTrigger triggerNode="0>0"/></unloadTrigger>
        <unloadTrigger fillTypes="MANURE"/>
    </sellingStation></productionPoint></placeable>"#,
    )?;
    let roles = placeable::prepare(&mut xml, &scene, &paths, false)?;
    assert!(roles.values().any(|&v| v == "DYN_OBJECT_TRIGGER"));
    let bale = xml.iter_tag("baleTrigger").next().unwrap();
    assert_eq!(xml.tag(xml.parent(bale).unwrap()), "sellingStation");
    assert_eq!(xml.get_raw(bale, "fillTypes"), Some("SILAGE"));
    assert_eq!(xml.iter_tag("unloadTrigger").count(), 1);
    let mut config = Document::parse(
        r#"<vehicle><airBlower template="DEFAULT_SOWING_AIR_BLOWER"/><work template="HARVESTER_TOOL_WORK"/><sound template="custom"/></vehicle>"#,
    )?;
    vehicle_xml::prepare(
        &mut config,
        &scene,
        &paths,
        Path::new(""),
        &mut BTreeMap::new(),
        &mut vec![],
    )?;
    let text = config.write();
    for value in ["defaultSowingAirBlower", "harvesterToolWork", "custom"] {
        assert!(text.contains(value));
    }
    Ok(())
}

#[test]
fn legacy_shader_features() {
    for (old, new) in [
        ("windBend_colorMask_vtxColor", "windBend_vtxColor"),
        ("uvRotate_colorMask", "uvTransform"),
        ("uvScroll", "uvTransform"),
    ] {
        assert_eq!(vehicle::variation(old), Some(new));
    }
}

#[test]
#[ignore = "Lokale LS22- und LS25-Daten"]
fn color_mask_alpha_and_shop_slot() -> Result<()> {
    let dir = temp_dir("color_mask");
    let paths = PathConfig::default();
    for (pack, scene, config) in [
        (
            "claasTucano550_580_Pack_crossplay",
            "vario770.i3d",
            "vario770.xml",
        ),
        ("Quadro_Pro_Baler_Pack", "Quadro_V.i3d", "Quadro_V.xml"),
    ] {
        let zip = dir.join(format!("FS22_{pack}.zip"));
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../samples/to_convert")
                .join(zip.file_name().unwrap()),
            &zip,
        )?;
        let desc = super::super::super::extract(&zip, &paths)?;
        let dest = dir.join(format!("FS25_{pack}"));
        Plan::scan(&desc)?.write(&dest, &paths, &old_data(&paths), true)?;
        let doc = read(&dest.join(scene))?;
        let vehicle = read(&dest.join(config))?;
        if scene == "vario770.i3d" {
            let mat = doc
                .iter_tag("Material")
                .find(|&n| doc.get_raw(n, "materialId") == Some("11"))
                .unwrap();
            let id = doc.get_raw(doc.find(mat, "Texture").unwrap(), "fileId");
            let file = doc
                .iter_tag("File")
                .find(|&n| doc.get_raw(n, "fileId") == id)
                .unwrap();
            let path = dest.join(doc.get_raw(file, "filename").unwrap());
            assert_eq!(
                assets::load_texture(&path, &Default::default())?.format,
                assets::TexFormat::Bc3
            );
            let pixels = assets::load_texture(
                &assets::resolve_texture_path(&path).unwrap(),
                &Default::default(),
            )?
            .decode_level(0)?;
            let source = assets::load_texture(
                &desc
                    .parent()
                    .unwrap()
                    .join("textures/vario770Alfa_diffuse.dds"),
                &Default::default(),
            )?
            .decode_level(0)?;
            assert_eq!(pixels.len(), source.len());
            assert!(pixels
                .chunks_exact(4)
                .zip(source.chunks_exact(4))
                .all(|(p, s)| p[..3] == [255; 3] && p[3].abs_diff(s[3]) <= 19));
        } else {
            let group = vehicle
                .find(vehicle.root(), "baseColorConfigurations")
                .unwrap();
            let m = vehicle.find(group, "material").unwrap();
            let slot = vehicle.get_raw(m, "materialSlotName").unwrap();
            assert!(slot.starts_with("Quadro_mat_") && slot.ends_with("_color0"));
            assert!(!vehicle.iter_tag("designConfiguration").any(|n| vehicle
                .children(n)
                .any(|c| vehicle.get_raw(c, "materialSlotName") == Some(slot))));
        }
    }
    Ok(())
}

/// A small building mod. `l10n` is the modDesc l10n block.
fn shed_mod(dir: &Path, l10n: &str) -> Result<PathBuf> {
    let root = dir.join("FS22_Shed");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("modDesc.xml"),
        format!(r#"<modDesc descVersion="79">{l10n}<storeItems><storeItem xmlFilename="shed.xml"/></storeItems></modDesc>"#),
    )?;
    fs::write(
        root.join("shed.xml"),
        r#"<placeable type="simplePlaceable"><storeData><name><en>Shed &amp; Co</en><de>Schuppen</de><it>Capanno</it></name></storeData><base><filename>shed.i3d</filename></base></placeable>"#,
    )?;
    fs::write(root.join("shed.i3d"), "<i3D><Scene/></i3D>")?;
    Ok(root.join("modDesc.xml"))
}

fn shop_key(dest: &Path) -> Result<String> {
    let shed = read(&dest.join("shed.xml"))?;
    let name = shed.iter_tag("name").next().unwrap();
    let text = shed.text(shed.child_nodes(name)[0]).unwrap().trim().to_owned();
    Ok(text.strip_prefix("$l10n_").unwrap().to_owned())
}

#[test]
fn building_name_inline_in_moddesc() -> Result<()> {
    let dir = temp_dir("l10n_inline");
    let desc = shed_mod(&dir, r#"<l10n><text name="other"><en>x</en></text></l10n>"#)?;
    let dest = dir.join("FS25_Shed");
    Plan::scan(&desc)?.write(&dest, &Default::default(), &dir.join("FS22/data"), false)?;
    let key = shop_key(&dest)?;
    let meta = read(&dest.join("modDesc.xml"))?;
    let text = meta
        .iter_tag("text")
        .find(|&n| meta.get_raw(n, "name") == Some(key.as_str()))
        .unwrap();
    let langs = meta
        .children(text)
        .map(|n| (meta.tag(n).to_owned(), meta.text(meta.child_nodes(n)[0]).unwrap().to_owned()))
        .collect::<Vec<_>>();
    assert_eq!(
        langs,
        [("en".into(), "Shed &amp; Co".into()), ("de".into(), "Schuppen".into()), ("it".into(), "Capanno".into())]
    );
    Ok(())
}

#[test]
fn building_name_in_translation_files() -> Result<()> {
    let dir = temp_dir("l10n_files");
    let desc = shed_mod(&dir, r#"<l10n filenamePrefix="translations/translation"/>"#)?;
    let lang = desc.with_file_name("translations");
    fs::create_dir(&lang)?;
    fs::write(lang.join("translation_en.xml"), r#"<l10n><texts><text name="a" text="A"/></texts></l10n>"#)?;
    fs::write(lang.join("translation_de.xml"), r#"<l10n><elements><e k="a" v="A"/></elements></l10n>"#)?;
    fs::write(lang.join("translation_fr.xml"), r#"<l10n><texts><text name="a" text="A"/></texts></l10n>"#)?;
    let dest = dir.join("FS25_Shed");
    Plan::scan(&desc)?.write(&dest, &Default::default(), &dir.join("FS22/data"), false)?;
    let key = shop_key(&dest)?;
    assert!(!fs::read_to_string(dest.join("modDesc.xml"))?.contains(&key));
    for (file, tag, k, v, expected) in [
        ("translation_en.xml", "text", "name", "text", "Shed & Co"),
        ("translation_de.xml", "e", "k", "v", "Schuppen"),
        ("translation_fr.xml", "text", "name", "text", "Shed & Co"),
        ("translation_it.xml", "text", "name", "text", "Capanno"),
    ] {
        let doc = read(&dest.join("translations").join(file))?;
        let n = doc
            .iter_tag(tag)
            .find(|&n| doc.get_raw(n, k) == Some(key.as_str()))
            .unwrap_or_else(|| panic!("{file}"));
        assert_eq!(doc.get(n, v).as_deref(), Some(expected), "{file}");
        assert_eq!(doc.iter_tag(tag).any(|n| doc.get_raw(n, k) == Some("a")), file != "translation_it.xml");
    }
    Ok(())
}

#[test]
fn failed_write_leaves_no_partial_mod() -> Result<()> {
    let dir = temp_dir("partial_write");
    let desc = shed_mod(&dir, "")?;
    let root = desc.parent().unwrap();
    let old = dir.join("FS22/data");
    fs::create_dir_all(&old)?;
    fs::write(old.join("logo.dds"), "22")?;
    fs::create_dir(root.join("extraTextures"))?;
    fs::write(root.join("extraTextures/logo.dds"), "mod")?;
    fs::write(
        root.join("shed.i3d"),
        r#"<i3D><Files><File fileId="1" filename="$data/logo.png"/></Files><Scene/></i3D>"#,
    )?;
    let data = dir.join("FS25/data");
    fs::create_dir_all(&data)?;
    let dest = dir.join("FS25_Shed");
    assert!(Plan::scan(&desc)?
        .write(&dest, &PathConfig::with_data_dir(data), &old, false)
        .is_err());
    let mut left = fs::read_dir(&dir)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<std::io::Result<Vec<_>>>()?;
    left.sort();
    assert_eq!(left, ["FS22", "FS22_Shed", "FS25"]);
    Ok(())
}

#[test]
fn hub_color_names_and_values() -> Result<()> {
    let dir = temp_dir("hub_colors");
    fs::write(dir.join("hub.xml"), "<hub/>")?;
    let hub = dir.join("hub.xml").canonicalize()?;
    let legacy = BTreeMap::from([("MOD_RED".to_owned(), "0.5 0 0".to_owned())]);
    for (value, expected) in [
        ("0.1 0.2 0.3 0", r#"<hubMaterial materialTemplateName="metalPainted"><colorScale value="0.1 0.2 0.3"/></hubMaterial>"#),
        ("MOD_RED", r#"<hubMaterial materialTemplateName="metalPainted"><colorScale value="0.5 0 0"/></hubMaterial>"#),
        ("SHARED_BLACK1", r#"<hubMaterial materialTemplateName="SHARED_BLACK1"/>"#),
    ] {
        let mut config = Document::parse(r#"<vehicle><wheels><hubs><hub filename="hub.xml"/></hubs></wheels></vehicle>"#)?;
        let hubs = BTreeMap::from([(hub.clone(), value.to_owned())]);
        dependencies::hub_material(&mut config, &dir.canonicalize()?, &hubs, &legacy, &mut vec![])?;
        let compact = config.write().split_whitespace().collect::<Vec<_>>().join(" ").replace("> <", "><");
        assert!(compact.contains(expected), "{value}: {compact}");
    }
    let mut config = Document::parse(r#"<vehicle><hub filename="hub.xml"/></vehicle>"#)?;
    let mut log = vec![];
    let hubs = BTreeMap::from([(hub, "SHARED_BLACK1".to_owned())]);
    dependencies::hub_material(&mut config, &dir.canonicalize()?, &hubs, &legacy, &mut log)?;
    assert!(log.iter().any(|l| l.contains("hub color")));
    Ok(())
}

#[test]
#[ignore = "Lokale LS22-Testmods und Spielinstallationen"]
fn sprayers_and_combine() -> Result<()> {
    let paths = PathConfig::default();
    let mut failures = Vec::new();
    for model in [
        "amazonePantera4502",
        "DammannProfiClassTandem",
        "claasLexion",
    ] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../samples/FS22_{model}_betterGE"));
        let dest = std::env::var_os("BETTERGE_CORPUS_OUTPUT").map_or_else(
            || temp_dir(model).join("converted"),
            |dir| PathBuf::from(dir).join(format!("FS25_{model}")),
        );
        Plan::scan(&root.join("modDesc.xml"))?.write(&dest, &paths, &old_data(&paths), true)?;
        let mut check = |file: &str, required: &[&str], obsolete: &[&str]| -> Result<()> {
            let text = std::fs::read_to_string(dest.join(file))?;
            for s in required {
                if !text.contains(s) {
                    failures.push(format!("{file} fehlt {s}"));
                }
            }
            for s in obsolete {
                if text.contains(s) {
                    failures.push(format!("{file} enthält {s}"));
                }
            }
            Ok(())
        };
        match model {
            "amazonePantera4502" => check(
                "amazonePantera4502.xml",
                &["<category>sprayers</category>"],
                &[],
            )?,
            "DammannProfiClassTandem" => {
                check(
                    "xml/profiClassTandem.xml",
                    &[
                        "defaultSprayer",
                        "hellaWorkingLight05.xml",
                        "<reverseLight ",
                    ],
                    &["<reverseLights>", "DEFAULT_SPRAYER"],
                )?;
                check("xml/backlight_top.xml", &["staticLightCompound"], &["0|1"])?;
            }
            _ => {
                for file in ["lexion.xml", "lexion_us.xml"] {
                    check(
                        file,
                        &[
                            "shaderParameterName=\"scrollPos\"",
                            "rearLight54_left01.xml",
                            "rearLight54_right01.xml",
                            "<sounds filename=",
                        ],
                        &[
                            "scrollPosition",
                            "lexion8000/sounds",
                            "rearLight54_left1.xml",
                            "rearLight54_right1.xml",
                        ],
                    )?;
                }
                check("lexion.i3d", &["uvTransform_vmaskUV2"], &["Decal_uvScroll"])?;
                check(
                    "crawlers/terraTracLexion.i3d",
                    &["motionPathRubber_vmaskUV2", "trackArray"],
                    &["mTrackArray"],
                )?;
                check(
                    "crawlers/terraTracLexion.xml",
                    &["scrollPos"],
                    &["scrollPosition"],
                )?;
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

#[test]
fn vehicle_shop_and_animation_migration() -> Result<()> {
    let dir = temp_dir("shop_animations");
    let mut paths = PathConfig::default();
    paths.data_dir = dir.join("data");
    fs::create_dir_all(paths.data_dir.join("vehicles"))?;
    fs::write(paths.data_dir.join("vehicles/keep.xml"), "<vehicle/>")?;
    let mut xml = Document::parse(
        r#"<vehicle>
        <storeData><category>sprayerVehicles</category><combinations>
            <combination xmlFilename="$data/vehicles/keep.xml"/>
            <combination xmlFilename="$data/vehicles/missing.xml"/>
            <combination xmlFilename="local.xml"/>
        </combinations></storeData>
        <work template="DEFAULT_SPRAYER"/>
        <animationNode shaderParameterName="scrollPosition"/>
        <animationNode class="Custom" shaderParameterName="scrollPosition"/>
    </vehicle>"#,
    )?;
    let scene = Document::parse("<i3D><Scene/></i3D>")?;
    vehicle_xml::prepare(
        &mut xml,
        &scene,
        &paths,
        &dir,
        &mut BTreeMap::new(),
        &mut vec![],
    )?;
    let out = xml.write();
    assert!(out.contains("<category>sprayers</category>"));
    assert!(out.contains("keep.xml") && out.contains("local.xml"));
    assert!(out.contains("missing.xml"));
    assert!(out.contains("defaultSprayer"));
    assert!(out.contains(r#"shaderParameterName="scrollPos""#));
    assert!(out.contains(r#"class="Custom" shaderParameterName="scrollPosition""#));
    assert_eq!(
        vehicle::variation("Decal_uvScroll"),
        Some("uvTransform_vmaskUV2")
    );
    Ok(())
}

#[test]
fn tractor_sound_and_upper_links() -> Result<()> {
    let dir = temp_dir("tractor_links");
    let mut paths = PathConfig::default();
    paths.data_dir = dir.join("data");
    let sound = "vehicles/johnDeere/series7R/sounds/series7R.xml";
    for asset in [
        sound,
        "shared/assets/upperLinks/walterscheidHO_90_600.xml",
        "shared/assets/upperLinks/johnDeereUpperlink.xml",
        "shared/assets/upperLinks/johnDeereUpperlink.i3d",
    ] {
        let file = paths.data_dir.join(asset);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, "<asset/>")?;
    }
    let mut xml = Document::parse(
        r#"<vehicle>
        <sounds filename="$data/vehicles/johnDeere/series7810/sounds/series7810.xml"/>
        <sounds filename="$data/vehicles/unknown/sounds/missing.xml"/>
        <sounds filename="$data/vehicles/johnDeere/series7R/sounds/series7R.xml"/>
        <topArm filename="$data/shared/assets/upperLinks/walterscheid03.i3d" color2="GREEN"/>
        <topArm filename="$data/shared/assets/upperLinks/johnDeereUpperlink.i3d" color2="A" materialTemplateName2="B"/>
        <topArm filename="$data/shared/assets/upperLinks/missing.i3d"/>
        <topArm filename="local.i3d"/>
    </vehicle>"#,
    )?;
    let scene = Document::parse("<i3D><Scene/></i3D>")?;
    let mut log = vec![];
    Resolver::new(&paths, &dir.join("old"), &dir, None, Choice::Substitute)
        .apply(&mut xml, &mut log)?;
    vehicle_xml::prepare(
        &mut xml,
        &scene,
        &paths,
        &dir,
        &mut BTreeMap::new(),
        &mut log,
    )?;
    let out = xml.write();
    assert!(!out.contains("7810") && out.contains(sound), "{out}");
    assert!(out.contains("missing.xml"));
    let errors: Vec<_> = log.iter().filter(|s| s.starts_with("Error")).collect();
    assert_eq!(errors.len(), 4);
    assert!(errors[0].contains("7810") && errors[0].contains(sound));
    assert!(errors[1].contains("missing.xml") && errors[1].contains("no replacement"));
    assert!(out.contains("walterscheidHO_90_600.xml"));
    assert!(out.contains("johnDeereUpperlink.xml"));
    assert!(out.contains("missing.i3d") && out.contains("local.i3d"));
    assert!(out.contains(r#"materialTemplateName2="GREEN""#));
    assert!(out.contains(r#"materialTemplateName2="B""#) && !out.contains("color2="));
    Ok(())
}

#[test]
#[ignore = "Lokale LS22-Originale aus samples"]
fn tractor_and_cowshed_samples() -> Result<()> {
    let paths = PathConfig::default();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let out = std::env::var_os("BETTERGE_TRACTOR_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("tractor_cowshed"));
    for (model, file, expected) in [
        (
            "largeCowshed3_3",
            "husbandryCowLarge4.xml",
            vec![r#"color="0.005 0.005 0.012""#],
        ),
        (
            "JohnDeere7030premium",
            "johndeere7030premium.xml",
            vec![
                "series7R/sounds/series7R.xml",
                "walterscheidHO_90_600.xml",
                "johnDeereUpperlink.xml",
                r#"materialTemplateName2="JOHNDEERE_GREEN1""#,
            ],
        ),
    ] {
        let src = samples.join(format!("FS22_{model}_betterGE"));
        let dest = out.join(format!("FS25_{model}"));
        let plan = Plan::scan(&src.join("modDesc.xml"))?;
        let report = plan.write(&dest, &paths, &old_data(&paths), true)?;
        for line in report
            .lines()
            .filter(|l| l.contains("Check") || l.contains("missing"))
        {
            println!("{line}");
        }
        let xml = read(&dest.join(file))?.write();
        if model == "JohnDeere7030premium" {
            let count = report.lines().filter(|s| s.starts_with("Error – ")).count();
            assert!(count >= 3);
            assert!(report.contains(&format!(" · {count} errors")), "{report}");
            assert!(report.lines().any(|line| line.starts_with("Error")
                && line.contains("series7810.xml") && line.contains("series7R.xml")));
        }
        for token in expected {
            assert!(xml.contains(token), "{file}: {token}");
        }
        assert!(!xml.contains(r#"color="SHED_"#));
    }
    Ok(())
}

#[test]
fn replacement_choices_and_similarity() -> Result<()> {
    let dir = temp_dir("replacement_policy");
    let data = dir.join("data");
    let old = dir.join("old");
    fs::create_dir_all(data.join("lights"))?;
    fs::create_dir_all(old.join("sounds"))?;
    fs::write(data.join("lights/rearLightLeft02.xml"), "<light/>")?;
    fs::write(data.join("lights/rearLightRight01.xml"), "<light/>")?;
    let paths = PathConfig::with_data_dir(&data);
    let source = r#"<vehicle><sharedLight filename="$data/lights/rearLightLeft01.xml"/>
        <sharedLight filename="$data/lights/rearLightLeft01.xml"/>
        <sounds filename="$data/sounds/motor.xml"/></vehicle>"#;
    fs::write(
        old.join("sounds/motor.xml"),
        r#"<sounds><start file="start.wav"/></sounds>"#,
    )?;
    fs::write(old.join("sounds/start.ogg"), b"audio")?;
    let mut xml = Document::parse(source)?;
    let mut resolver = Resolver::new(&paths, &old, &dir, None, Choice::Keep);
    let mut log = vec![];
    resolver.apply(&mut xml, &mut log)?;
    assert_eq!(xml.write(), source);
    assert_eq!(log.len(), 2);
    assert!(resolver.copies.is_empty());
    let mut resolver = Resolver::new(&paths, &old, &dir, None, Choice::Substitute);
    resolver.apply(&mut xml, &mut vec![])?;
    assert_eq!(xml.write().matches("rearLightLeft02.xml").count(), 2);
    assert!(resolver
        .copies
        .contains_key(Path::new("extraSounds/sounds/start.ogg")));
    fs::write(data.join("lights/rearLightLeft03.xml"), "<light/>")?;
    fs::write(
        old.join("sounds/motor.xml"),
        r#"<sounds><start file="start.wav"/><stop file="absent.wav"/></sounds>"#,
    )?;
    let mut xml = Document::parse(source)?;
    let mut resolver = Resolver::new(&paths, &old, &dir, None, Choice::Substitute);
    resolver.apply(&mut xml, &mut vec![])?;
    assert!(resolver.copies.is_empty());
    assert_eq!(xml.write(), source);
    Ok(())
}

#[test]
#[ignore = "Lokale FS22- und FS25-Installation und John-Deere-Mod"]
fn tractor_original_sound_copy() -> Result<()> {
    let paths = PathConfig::default();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/FS22_JohnDeere7030premium_betterGE");
    let out = std::env::var_os("BETTERGE_SOUND_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("tractor_sound_copy"));
    let dest = out.join("FS25_JohnDeere7030premium");
    let plan = Plan::scan(&src.join("modDesc.xml"))?;
    let (tx, rx) = std::sync::mpsc::channel::<Question>();
    let replies = std::thread::spawn(move || {
        for q in rx {
            println!("{} {}", q.title, q.detail);
            q.reply.send((q.recommended, false)).unwrap();
        }
    });
    let asker = Asker::new(tx, false);
    let report = plan.convert_to(
        &dest,
        &paths,
        &old_data(&paths),
        true,
        Some(&asker),
        Choice::Keep,
        None,
    )?;
    drop(asker);
    replies.join().unwrap();
    let prefix = "extraSounds/vehicles/johnDeere/series7810/sounds/";
    let config = read(&dest.join("johndeere7030premium.xml"))?.write();
    assert!(
        config.contains(&format!("{prefix}series7810.xml")),
        "{report}"
    );
    let sounds = read(&dest.join(format!("{prefix}series7810.xml")))?.write();
    assert!(sounds.contains(&format!("{prefix}series7810_loop.gls")));
    assert!(sounds.contains("honkJohnDeere6250R"));
    assert!(dest.join(format!("{prefix}series7810_loop.gls")).is_file());
    let kept = temp_dir("tractor_keep").join("FS25_JohnDeere7030premium");
    plan.convert_to(
        &kept,
        &paths,
        &old_data(&paths),
        true,
        None,
        Choice::Keep,
        None,
    )?;
    let original = read(&kept.join("johndeere7030premium.xml"))?.write();
    assert!(original.contains("$data/vehicles/johnDeere/series7810/sounds/series7810.xml"));
    assert!(original.contains("$data/shared/assets/starfire.i3d"));
    assert!(original.contains("$data/shared/assets/upperLinks/walterscheid03.i3d"));
    assert!(!kept.join("extraSounds").exists() && !kept.join("extraShared").exists());
    Ok(())
}

#[test]
#[ignore = "Alle lokalen Originalmods aus samples und samples/to_convert"]
fn full_sample_sweep() -> Result<()> {
    let paths = PathConfig::default();
    let old = old_data(&paths);
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let out = std::env::var_os("BETTERGE_SWEEP")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp_dir("sweep"));
    fs::create_dir_all(&out)?;
    let mut sources = BTreeMap::new();
    for dir in [samples.clone(), samples.join("to_convert")] {
        // The folder with the selection is optional.
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(dir)? {
            let file = entry?.path();
            let name = file.file_stem().unwrap().to_string_lossy();
            let key = name.trim_end_matches("_betterGE");
            if !key.starts_with("FS22_") || key.ends_with("_converted") {
                continue;
            }
            if file.join("modDesc.xml").is_file() {
                sources.insert(key.to_string(), file);
            } else if file.extension().is_some_and(|s| s == "zip") {
                sources.entry(key.to_string()).or_insert(file);
            }
        }
    }
    // Only the given archives, e.g. a selection from another folder. They are
    // copied before unpacking.
    if let Some(list) = std::env::var_os("BETTERGE_SOURCES") {
        sources = std::env::split_paths(&list)
            .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))
            .collect();
    }
    let mut failed = vec![];
    let work = temp_dir("sweep_sources");
    let index = catalog::analyzed(&paths.data_dir, &old)?;
    let baseline = std::env::var_os("BETTERGE_BASELINE").map(PathBuf::from);
    let mut comparison=vec!["FS22 → FS25 · Vergleich der konvertierten Testmods".to_owned(),index.rule_summary(),
        "Beide Ausgaben wurden mit demselben Validator geprüft. − behoben, + neu, = verblieben.".into()];
    let (mut before_count, mut after_count, mut added) = (0, 0, 0);
    let (mut first_runs, mut first_findings) = (0, 0);
    // Mods are independent. A few workers keep the sweep short without
    // exhausting memory on the large texture packs.
    let queue = std::sync::Mutex::new(sources.into_iter());
    let results = std::sync::Mutex::new(BTreeMap::new());
    let run = |name: &str, file: &Path| -> std::result::Result<_, String> {
        let convert = || -> Result<Option<(Option<BTreeSet<String>>, BTreeSet<String>)>> {
            let desc = if file.is_dir() {
                file.join("modDesc.xml")
            } else {
                let archive = work.join(file.file_name().unwrap());
                fs::copy(file, &archive)?;
                super::super::super::extract(&archive, &paths)?
            };
            let dest = out.join(suggested_name(name));
            Plan::scan(&desc)?.convert_to(
                &dest,
                &paths,
                &old,
                true,
                None,
                Choice::Substitute,
                Some(&index),
            )?;
            let Some(base) = &baseline else {
                return Ok(None);
            };
            let check = |p: &Path| {
                catalog::validate::run(p, &paths.data_dir, Some(&index))
                    .map(|v| v.lines().into_iter().skip(1).collect::<BTreeSet<_>>())
            };
            let previous = base.join(suggested_name(name));
            let before = if !previous.exists() && base.is_dir() {
                None
            } else {
                Some(check(&previous)?)
            };
            Ok(Some((before, check(&dest)?)))
        };
        convert().map_err(|e| e.to_string())
    };
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let Some((name, file)) = queue.lock().unwrap().next() else {
                    break;
                };
                let result = run(&name, &file);
                results.lock().unwrap().insert(name, result);
            });
        }
    });
    for (name, result) in results.into_inner().unwrap() {
        match result {
            Err(e) => failed.push(format!("{name} – {e}")),
            Ok(None) => {}
            Ok(Some((None, b))) => {
                first_runs += 1;
                first_findings += b.len();
                comparison.push(format!("{name} · ohne Vergleichsausgabe · {} Befunde", b.len()));
                comparison.extend(b.iter().map(|msg| format!("  · {msg}")));
            }
            Ok(Some((Some(a), b))) => {
                before_count += a.len();
                after_count += b.len();
                added += b.difference(&a).count();
                comparison.push(format!("{name} · {} → {} Befunde", a.len(), b.len()));
                comparison.extend(a.difference(&b).map(|msg| format!("  − {msg}")));
                comparison.extend(b.difference(&a).map(|msg| format!("  + {msg}")));
                comparison.extend(b.intersection(&a).map(|msg| format!("  = {msg}")));
            }
        }
    }
    if baseline.is_some() {
        comparison.insert(
            1,
            format!("{before_count} → {after_count} Befunde · {added} neu · separat {first_runs} ohne Vergleichsausgabe mit {first_findings} Befunden"),
        );
        fs::File::create_new(out.join("Vergleich.txt"))?
            .write_all(comparison.join("\n").as_bytes())?;
    }
    assert!(failed.is_empty(), "{failed:#?}");
    Ok(())
}

#[test]
#[ignore = "Lokale LS22-Testmods und Spielinstallationen"]
fn rotating_headers_shared_windows_and_slide_lights() -> Result<()> {
    let paths = PathConfig::default();
    let dir = temp_dir("rotating_headers");
    let convert = |name: &str| convert_sample(name, &dir, &paths);
    // Every material of the named nodes, with its variation and parameters.
    let materials = |doc: &Document, shape: &str| {
        let ids = doc
            .iter_tag("Shape")
            .filter(|&n| doc.get_raw(n, "name") == Some(shape))
            .flat_map(|n| i3dxml::id_list(doc.get_raw(n, "materialIds").unwrap()).flatten())
            .collect::<BTreeSet<_>>();
        assert!(!ids.is_empty(), "{shape}");
        doc.iter_tag("Material")
            .filter(|&m| ids.contains(&doc.get_raw(m, "materialId").unwrap().parse().unwrap()))
            .collect::<Vec<_>>()
    };
    let has = |doc: &Document, m, key: &str| {
        doc.children(m).any(|n| doc.get_raw(n, "name") == Some(key))
    };

    let cx7 = convert("NewHolland_CX7_crossplay")?;
    let doc = read(&cx7.join("xmlFilename/header4418N.i3d"))?;
    // FS25 ships the same header: cutters use two materials, the others one.
    for (shape, count) in [("cutters", 2), ("rotationPartLeft", 1), ("rotationPartRight", 1)] {
        let mats = materials(&doc, shape);
        assert_eq!(mats.len(), count, "{shape}");
        for m in mats {
            assert_eq!(doc.get_raw(m, "customShaderVariation"), Some("vtxRotate"));
            assert!(has(&doc, m, "trackArray") && has(&doc, m, "detailDiffuse"));
            assert!(!has(&doc, m, "colorMat0") && !has(&doc, m, "mTrackArray"));
        }
    }
    let doc = read(&cx7.join("cx7.i3d"))?;
    for m in materials(&doc, "twofill") {
        assert_eq!(doc.get_raw(m, "customShaderVariation"), None);
        assert!(has(&doc, m, "detailDiffuse") && !has(&doc, m, "colorMat0"));
    }
    // The FS22 node paths only fit the FS22 scene, although FS25 has a scene
    // with the same file name.
    let xml = read(&cx7.join("xmlFilename/n70_30.xml"))?;
    assert!(cx7.join("extraVehicles/nardi/n70_30/n70_30.i3d").is_file());
    assert!(xml.write().contains("<filename>extraVehicles/nardi/n70_30/n70_30.i3d</filename>"));
    assert!(!xml.write().contains("defaultHydraulicSound") && !xml.write().contains("colorMat"));
    let xml = read(&cx7.join("xmlFilename/n60_30.xml"))?;
    assert_eq!(xml.iter_tag("lockPosition").count(), 2);

    let merlo = convert("MerloP417")?;
    let doc = read(&merlo.join("MerloP417.i3d"))?;
    for shape in ["windowTint", "windowNoTint", "windowFront"] {
        for m in materials(&doc, shape) {
            assert!(has(&doc, m, "detailDiffuse") && !has(&doc, m, "RDT"), "{shape}");
        }
    }

    let pantera = convert("amazonePantera4502")?;
    let doc = read(&pantera.join("amazonePantera4502.i3d"))?;
    for m in materials(&doc, "turnLightLeft_slide") {
        assert_eq!(doc.get_raw(m, "customShaderVariation"), Some("staticLight_vertex_slide"));
        assert!(has(&doc, m, "blinkSimple") && has(&doc, m, "lightIds0") && !has(&doc, m, "colorMat0"));
        let mask = doc.children(m).find(|&n| doc.get_raw(n, "name") == Some("lightTypeBitMask"));
        assert_eq!(doc.get_raw(mask.unwrap(), "value"), Some("3"));
    }
    Ok(())
}

/// Without an FS22 installation the FS25 scene stays referenced, with a note.
#[test]
fn external_scene_prefers_fs22_and_falls_back() -> Result<()> {
    for installed in [true, false] {
        let dir = temp_dir(if installed { "external_fs22" } else { "external_fs25" });
        let root = dir.join("FS22_Trailer");
        let (old, mut paths) = (dir.join("old/data"), PathConfig::default());
        paths.data_dir = dir.join("new/data");
        fs::create_dir_all(&root)?;
        let rel = "vehicles/brand/trailer.i3d";
        for data in [Some(&paths.data_dir), installed.then_some(&old)].into_iter().flatten() {
            fs::create_dir_all(data.join("vehicles/brand"))?;
            fs::write(data.join(rel), "<i3D><Scene/></i3D>")?;
        }
        fs::create_dir_all(&old)?;
        fs::write(root.join("own.i3d"), "<i3D><Scene/></i3D>")?;
        fs::write(
            root.join("modDesc.xml"),
            r#"<modDesc descVersion="60"><storeItems><storeItem xmlFilename="a.xml"/><storeItem xmlFilename="b.xml"/></storeItems></modDesc>"#,
        )?;
        for (file, scene) in [("a.xml", format!("$data/{rel}")), ("b.xml", "own.i3d".into())] {
            fs::write(
                root.join(file),
                format!(r#"<vehicle type="trailer"><base><filename>{scene}</filename></base></vehicle>"#),
            )?;
        }
        let dest = dir.join("FS25_Trailer");
        let plan = Plan::scan(&root.join("modDesc.xml"))?;
        let log = plan.write(&dest, &paths, &old, false)?;
        let xml = fs::read_to_string(dest.join("a.xml"))?;
        assert_eq!(xml.contains("extraVehicles/brand/trailer.i3d"), installed, "{xml}");
        assert_eq!(xml.contains("$data/vehicles/brand/trailer.i3d"), !installed);
        assert_eq!(dest.join("extraVehicles/brand/trailer.i3d").is_file(), installed);
        assert_eq!(log.contains("FS22 scene missing"), !installed, "{log}");
    }
    Ok(())
}

/// An open file in the finished folder blocks its rename on Windows.
#[cfg(windows)]
#[test]
fn publishing_waits_for_scanners() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = temp_dir("publish");
    let staging = dir.join("staging");
    fs::create_dir(&staging)?;
    fs::write(staging.join("a.dds"), "x")?;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(staging.join("a.dds"))?;
    assert!(fs::rename(&staging, dir.join("done")).is_err());
    let scanner = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        drop(held);
    });
    publish(&staging, &dir.join("done"))?;
    scanner.join().unwrap();
    assert!(dir.join("done/a.dds").is_file());
    Ok(())
}

/// Converts an original mod from `samples`, unpacked or as ZIP.
fn convert_sample(name: &str, dir: &Path, paths: &PathConfig) -> Result<PathBuf> {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let folder = samples.join(format!("FS22_{name}_betterGE/modDesc.xml"));
    let desc = if folder.is_file() {
        folder
    } else {
        let zip = dir.join(format!("FS22_{name}.zip"));
        fs::copy(samples.join("to_convert").join(zip.file_name().unwrap()), &zip)?;
        super::super::super::extract(&zip, paths)?
    };
    let dest = dir.join(format!("FS25_{name}"));
    Plan::scan(&desc)?.write(&dest, paths, &old_data(paths), true)?;
    Ok(dest)
}

/// Warnings and errors from the FS25 log of 22.12.2026.
#[test]
#[ignore = "Lokale LS22-Testmods und Spielinstallationen"]
fn game_log_findings() -> Result<()> {
    let paths = PathConfig::default();
    let dir = temp_dir("game_log");
    let mut failures = vec![];
    let mut check = |ok: bool, what: &str| {
        if !ok {
            failures.push(what.to_owned());
        }
    };
    let shape = |doc: &Document, name: &str| {
        doc.iter_tag("Shape").find(|&n| doc.get_raw(n, "name") == Some(name)).unwrap()
    };
    let load = |file: &Path, id: &str| -> Result<shapes::Mesh> {
        let shapes = shapes::ShapesFile::from_bytes(&fs::read(file.with_extension("i3d.shapes"))?)?;
        Ok(shapes.mesh(id.parse()?).unwrap().clone())
    };

    let pantera = convert_sample("amazonePantera4502", &dir, &paths)?;
    let file = pantera.join("amazonePantera4502.i3d");
    let doc = read(&file)?;
    let cabin = shape(&doc, "cabin");
    let bones = doc.get_raw(cabin, "skinBindNodeIds").unwrap().split_whitespace().count();
    let Some(shapes::Skin::Weighted { weights, bone_indices }) =
        load(&file, doc.get_raw(cabin, "shapeId").unwrap())?.skin
    else {
        panic!("Skin fehlt");
    };
    check(
        weights.iter().zip(&bone_indices).all(|(w, b)| {
            w.iter().zip(b).all(|(&w, &b)| w == 0.0 || (b as usize) < bones)
        }),
        "Bone außerhalb der Bindung",
    );
    check(
        !fs::read_to_string(pantera.join("amazonePantera4502.xml"))?.contains("SLURRY_01"),
        "SLURRY_01",
    );
    for side in ["left", "right"] {
        let xml = fs::read_to_string(pantera.join(format!("lights/rearLight37_{side}.xml")))?;
        check(xml.contains("staticLightCompound"), "Lichtknoten rearLight37");
    }

    let cx7 = convert_sample("NewHolland_CX7_crossplay", &dir, &paths)?;
    let doc = read(&cx7.join("cx7.i3d"))?;
    let focus = doc.get_raw(shape(&doc, "shadowFocusBox"), "shapeId").unwrap();
    check(
        load(&cx7.join("cx7.i3d"), focus)?.options & shapes::opt::CPU_MESH != 0,
        "CPU-Mesh",
    );
    let xml = fs::read_to_string(cx7.join("cx7.xml"))?;
    check(!xml.contains("\"0 1 2 \""), "Leerzeichen am Ende");
    for inert in ["cabinLightGlass", "hellaWorkingLightRound_01_1", "workingLightSquare_02_02"] {
        check(!xml.contains(&format!("shaderNode=\"{inert}\"")), inert);
    }
    check(!xml.contains("<reverseLight shaderNode=\"REworkLightBack\""), "Lichtquelle als Shape");
    check(xml.contains("shaderNode=\"REworklightBackStatic\""), "gültiges Rücklicht fehlt");

    let siloking = convert_sample("SilokingFeedMixer_Package", &dir, &paths)?;
    let doc = read(&siloking.join("i3d/selfLineCompact1612.i3d"))?;
    for name in ["dashboard_symbol1_decal", "dashboard_symbol2_decal", "dashboard_symbol4_decal"] {
        let id = doc.get_raw(shape(&doc, name), "materialIds");
        let m = doc.iter_tag("Material").find(|&m| doc.get_raw(m, "materialId") == id).unwrap();
        check(doc.get_raw(m, "customShaderVariation") == Some("staticLight"), name);
    }
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

/// Defects of the original mod must not stop the conversion of its other parts.
#[test]
fn missing_wheel_models_do_not_stop_a_mod() -> Result<()> {
    let dir = temp_dir("missing_wheel_model");
    fs::write(dir.join("tire.i3d"), "<i3D/>")?;
    let wheel = Document::parse(
        r#"<wheel><default><tire filename="absent/tire.i3d"/><outerRim filename="tire.i3d"/></default></wheel>"#,
    )?;
    let root = dir.canonicalize()?;
    let files = dependencies::scenes(&wheel, &root, &mut Default::default())?;
    assert_eq!(files, [PathBuf::from("tire.i3d")]);
    Ok(())
}

fn parse(xml: &str) -> Document {
    Document::parse(xml).unwrap()
}

/// FS25 reads "0|2" below the first component, FS22 read it from the scene root.
#[test]
fn beacon_paths_and_static_lights() -> Result<()> {
    let dir = temp_dir("beacon_paths");
    let mut log = vec![];
    let mut blink = parse(
        r#"<beaconLight><filename>a.i3d</filename><rootNode node="6"/><light shaderNode="6|1" intensity="175" multiBlink="true"/><realLight node="6|2|0"/></beaconLight>"#,
    );
    dependencies::beacon(&mut blink, &dir, &mut log)?;
    let get = |d: &Document, tag: &str, key: &str| {
        d.iter_tag(tag).next().and_then(|n| d.get(n, key).map(|v| v.into_owned()))
    };
    assert_eq!(get(&blink, "rootNode", "node").as_deref(), Some("6>"));
    assert_eq!(get(&blink, "staticLight", "node").as_deref(), Some("6>1"));
    assert_eq!(get(&blink, "staticLight", "multiBlink").as_deref(), Some("true"));
    assert_eq!(get(&blink, "realLight", "node").as_deref(), Some("6>2|0"));
    assert!(blink.iter_tag("light").next().is_none());

    let mut rotate = parse(
        r#"<beaconLight><filename>a.i3d</filename><rootNode node="0"/><light shaderNode="0" intensity="250"/><rotator node="0|0" speed="0.015"/><realLight node="0|0|0"/></beaconLight>"#,
    );
    dependencies::beacon(&mut rotate, &dir, &mut log)?;
    assert_eq!(get(&rotate, "rootNode", "node").as_deref(), Some("0>"));
    assert_eq!(get(&rotate, "staticLight", "node").as_deref(), Some("0>"));
    assert_eq!(get(&rotate, "realLight", "node").as_deref(), Some("0>0|0"));

    // Base-game lamps were rebuilt, their FS25 definition replaces the old one.
    fs::write(
        dir.join("lamp.xml"),
        r#"<beaconLight><filename>$data/lamp.i3d</filename><variations><variation name="ROTATE"/><variation name="BLINK"/></variations></beaconLight>"#,
    )?;
    let mut base = parse(
        r#"<beaconLight><filename>$data/lamp.i3d</filename><rootNode node="0"/><light shaderNode="0|0" multiBlink="true"/><rotator node="0|0" speed="0"/></beaconLight>"#,
    );
    dependencies::beacon(&mut base, &dir, &mut log)?;
    assert_eq!(get(&base, "variation", "name").as_deref(), Some("BLINK"));
    assert!(base.iter_tag("rotator").next().is_none());
    Ok(())
}

/// FS25 skips a shared light whose link node is hidden while loading.
#[test]
fn lights_on_switched_nodes_get_a_visible_link() -> Result<()> {
    let mut scene = parse(
        r#"<i3D><Scene><TransformGroup name="root" nodeId="1"><TransformGroup name="lamp" nodeId="2"/><TransformGroup name="fixed" nodeId="3"/></TransformGroup></Scene></i3D>"#,
    );
    let mut config = parse(
        r#"<vehicle><objectChange node="lamp" visibilityActive="true" visibilityInactive="false"/><sharedLights><sharedLight linkNode="lamp" filename="a.xml"/><sharedLight linkNode="fixed" filename="a.xml"/></sharedLights><i3dMappings><i3dMapping id="lamp" node="0>0"/><i3dMapping id="fixed" node="0>1"/></i3dMappings></vehicle>"#,
    );
    let mut log = vec![];
    for _ in 0..2 {
        compat::visible_links(&mut config, &mut scene, &PathConfig::default(), &mut log)?;
    }
    let links = config
        .iter_tag("sharedLight")
        .map(|n| config.get(n, "linkNode").unwrap().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(links, ["0>0|0", "fixed"]);
    assert_eq!(scene.iter_tag("TransformGroup").count(), 4);
    Ok(())
}

#[test]
fn vehicle_xml_findings_from_the_second_game_log() -> Result<()> {
    let dir = temp_dir("second_game_log");
    let data = dir.join("data");
    fs::create_dir_all(data.join("sounds"))?;
    fs::write(
        data.join("sounds/soundTemplates.xml"),
        r#"<soundTemplates><template name="compressedAir"><volume><modifier type="BRAKE_TIME" value="0" modifiedValue="0"/></volume></template></soundTemplates>"#,
    )?;
    let mut xml = parse(
        r#"<vehicle>
        <physics repr="wheel" driveNode="wheel"/><physics repr="wheel" driveNode="drive"/>
        <topArm color="0.1 0.2 0.3 1" decalColor="SHARED_WHITE1"/>
        <objectChange node="a" massActive="1" centerOfMassActive="0 0.45 -"/>
        <wheelConfigurations><wheelConfiguration saveId="6"/><wheelConfiguration saveId="6"/><wheelConfiguration saveId="7"/></wheelConfigurations>
        <compressedAir template="compressedAir"><volume indoor="1"><modifier type="BRAKE_TIME" value="0" modifiedValue="0"/><modifier type="LOAD" value="0" modifiedValue="0"/></volume></compressedAir>
        </vehicle>"#,
    );
    let scene = parse("<i3D><Scene/></i3D>");
    vehicle_xml::prepare(
        &mut xml,
        &scene,
        &PathConfig::with_data_dir(&data),
        &dir,
        &mut BTreeMap::new(),
        &mut vec![],
    )?;
    let out = xml.write();
    assert!(!out.contains(r#"driveNode="wheel""#) && out.contains(r#"driveNode="drive""#));
    assert!(out.contains(r#"materialTemplateName="0.1 0.2 0.3""#), "{out}");
    assert!(out.contains(r#"decalMaterialTemplateName="SHARED_WHITE1""#));
    assert!(!out.contains("centerOfMassActive") && out.contains("massActive"));
    let ids = xml
        .iter_tag("wheelConfiguration")
        .map(|n| xml.get_raw(n, "saveId").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["6", "6_2", "7"]);
    assert!(!out.contains("BRAKE_TIME") && out.contains("LOAD"));
    Ok(())
}

/// Scripts are copied, but the log has to say clearly that nobody converted them.
#[test]
fn lua_scripts_are_reported() -> Result<()> {
    let dir = temp_dir("lua_error");
    let desc = shed_mod(&dir, "")?;
    let root = desc.parent().unwrap();
    fs::create_dir_all(root.join("scripts"))?;
    fs::write(root.join("scripts/Extra.lua"), "print('x')")?;
    fs::create_dir_all(root.join("hoses"))?;
    fs::write(
        &desc,
        fs::read_to_string(&desc)?.replace(
            "</modDesc>",
            r#"<connectionHoses><connectionHose xmlFilename="hoses/hoses.xml"/></connectionHoses></modDesc>"#,
        ),
    )?;
    fs::write(
        root.join("hoses/hoses.xml"),
        r#"<connectionHoses><material filename="hoses/holder.i3d"/></connectionHoses>"#,
    )?;
    fs::write(root.join("hoses/holder.i3d"), "<i3D><Scene/></i3D>")?;
    let paths = PathConfig::default();
    let mut plan = Plan::scan(&desc)?;
    let preview = plan.preview();
    assert!(preview.contains("0 errors") && preview.contains("Extra.lua") && preview.contains("not converted and disabled"), "{preview}");
    plan.keep_scripts = true;
    assert!(plan.preview().contains("1 errors"), "{}", plan.preview());
    let dest = dir.join("FS25_Shed");
    let report = plan.write(&dest, &paths, &old_data(&paths), false)?;
    let line = report.lines().find(|l| l.contains("Extra.lua")).unwrap();
    assert!(line.starts_with("Error – ") && line.contains("active unchanged"), "{line}");
    let summary = report.lines().find(|l| l.contains("XML entries")).unwrap();
    assert!(!summary.contains(" · 0 errors"), "{summary}");
    assert_eq!(fs::read_to_string(dest.join("scripts/Extra.lua"))?, "print('x')");
    // Scenes used only by the hose definitions are converted as well.
    assert!(!report.contains("Additional I3D unchanged"), "{report}");
    Ok(())
}

/// IHC 1455 of 25.12.2026: a typo in the original mod stopped the whole conversion.
#[test]
fn broken_texture_references_do_not_stop_the_mod() -> Result<()> {
    let dir = temp_dir("texture_typo");
    let desc = shed_mod(&dir, "")?;
    let (data, old) = (dir.join("FS25/data"), dir.join("FS22/data"));
    fs::create_dir_all(data.join("shared"))?;
    fs::create_dir_all(&old)?;
    fs::write(data.join("shared/clear_diffuse.dds"), "")?;
    fs::write(
        desc.with_file_name("shed.i3d"),
        r#"<i3D><Files><File fileId="1" filename="$data/shared/clear_diffuse.ddds"/><File fileId="2" filename="$data/shared/nowhere.png"/></Files><Materials><Material name="a" materialId="3"><Texture fileId="1"/></Material><Material name="b" materialId="4"><Texture fileId="2"/></Material></Materials><Scene/></i3D>"#,
    )?;
    let dest = dir.join("FS25_Shed");
    let report = Plan::scan(&desc)?.write(&dest, &PathConfig::with_data_dir(&data), &old, false)?;
    let scene = fs::read_to_string(dest.join("shed.i3d"))?;
    assert!(scene.contains(r#""$data/shared/clear_diffuse.dds""#), "{scene}");
    assert!(report.contains("nowhere.png is missing"), "{report}");
    Ok(())
}

/// Third log of 22.12.2026: the engine drops children of referenced nodes, so
/// a light link below a reference was missing in the game.
#[test]
fn light_links_do_not_hang_below_references() -> Result<()> {
    let mut scene = parse(
        r#"<i3D><Scene><TransformGroup name="root" nodeId="1"><Shape shapeId="1" name="a" nodeId="2" referenceId="9" referenceRuntimeLoaded="false"/><ReferenceNode name="b" nodeId="3" referenceId="9"/></TransformGroup></Scene></i3D>"#,
    );
    let mut config = parse(
        r#"<vehicle><objectChange node="0>0" visibilityActive="false"/><objectChange node="0>1" visibilityActive="false"/><sharedLight linkNode="0>0" filename="a.xml"/><sharedLight linkNode="0>1" filename="a.xml"/></vehicle>"#,
    );
    compat::visible_links(&mut config, &mut scene, &PathConfig::default(), &mut vec![])?;
    let links = config
        .iter_tag("sharedLight")
        .map(|n| config.get(n, "linkNode").unwrap().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(links, ["0>0|0", "0>1"]);
    let shape = scene.iter_tag("Shape").next().unwrap();
    assert!(scene.get_raw(shape, "referenceId").is_none());
    assert!(scene.get_raw(shape, "referenceRuntimeLoaded").is_none());
    Ok(())
}

/// Switching moving parts before the game has loaded them stops the vehicle.
#[test]
fn moving_part_switches_wait_for_loading_and_small_sounds_are_scaled() -> Result<()> {
    let dir = temp_dir("third_game_log");
    let (data, old) = (dir.join("data"), dir.join("old"));
    for (root, names) in [(&data, "clackVar2 loopLayer1"), (&old, "clackVar2Small loopLayer1Small")] {
        fs::create_dir_all(root.join("sounds"))?;
        let list = names.split(' ').map(|n| format!(r#"<template name="{n}"/>"#)).collect::<String>();
        fs::write(root.join("sounds/soundTemplates.xml"), format!("<soundTemplates>{list}</soundTemplates>"))?;
    }
    let mut xml = parse(
        r#"<vehicle><design2Configurations><design2Configuration><objectChange node="a" movingPartUpdateActive="true"/></design2Configuration></design2Configurations>
        <designConfigurations><designConfiguration><objectChange node="a" visibilityActive="true"/></designConfiguration></designConfigurations>
        <sound template="clackVar2Small" pitchScale="2"/><sound template="loopLayer1Small"/></vehicle>"#,
    );
    vehicle_xml::prepare(
        &mut xml,
        &parse("<i3D><Scene/></i3D>"),
        &PathConfig::with_data_dir(&data),
        &old,
        &mut BTreeMap::new(),
        &mut vec![],
    )?;
    let flag = |tag: &str| {
        let n = xml.iter_tag(tag).next().unwrap();
        xml.get_raw(n, "postLoadObjectChange").map(str::to_owned)
    };
    assert_eq!(flag("design2Configurations").as_deref(), Some("true"));
    assert_eq!(flag("designConfigurations"), None);
    let sounds = xml
        .iter_tag("sound")
        .map(|n| ["template", "volumeScale", "pitchScale"].map(|k| xml.get_raw(n, k).unwrap_or("")))
        .collect::<Vec<_>>();
    assert_eq!(sounds, [["clackVar2", "", "5"], ["loopLayer1", "0.5", "2"]]);
    assert_eq!(
        verified::asset("shared/assets/lights/hella/hellaWorkingLightOval_01_back.xml"),
        Some("shared/assets/lights/hella/hellaWorkingLight01.xml")
    );
    Ok(())
}

#[test]
fn modhub_vehicle_masks_and_categories() -> Result<()> {
    let mut scene = Document::parse(
        r#"<i3D><Scene><Shape name="body" dynamic="true" compound="true" collisionMask="2109442">
        <Shape name="floorCollision" compoundChild="true" collisionMask="16781578"/>
        <Shape name="tableMoveCol" compoundChild="true" collisionMask="16777216"/>
        <Shape name="moveTrigger" kinematic="true" trigger="true" collisionMask="2048"/>
        <Shape name="logGrabTrigger" kinematic="true" trigger="true" collisionMask="16777216"/>
        <Shape name="baleTrigger" kinematic="true" trigger="true" collisionMask="16777216"/>
        </Shape></Scene></i3D>"#,
    )?;
    vehicle::filters(&mut scene, true, false, &mut vec![])?;
    let masks = scene
        .iter_tag("Shape")
        .map(|n| scene.get_raw(n, "collisionFilterMask").unwrap_or("-"))
        .collect::<Vec<_>>();
    assert_eq!(masks, ["0xfe3ffb83", "0xfe3dfb83", "0xfe3ffb83", "0x800", "0x800", "0x40000"]);

    let empty = Document::parse("<i3D><Scene/></i3D>")?;
    for (old, parts, new) in [
        ("mowerVehicles", "<motorized/><mower/>", "mowers"),
        ("miscVehicles", "<motorized/>", "miscDrivables"),
        ("woodHarvesting", "<motorized/><woodHarvester/>", "forestryHarvesters"),
        ("woodHarvesting", "<woodHarvester/>", "forestryExcavatorTools"),
        ("woodHarvesting", "<motorized/><dynamicMountAttacher/>", "forestryForwarders"),
        ("wood", "<woodCrusher/>", "woodChippers"),
        ("wood", "<winch/>", "forestryWinches"),
        ("wood", "<treePlanter/>", "forestryPlanters"),
        ("wood", "<stumpCutter/>", "forestryStumpCutters"),
        ("wood", "", "forestryMisc"),
    ] {
        let mut doc = Document::parse(&format!(
            r#"<vehicle type="x"><storeData><category>{old}</category></storeData>{parts}</vehicle>"#
        ))?;
        vehicle_xml::prepare(&mut doc, &empty, &PathConfig::default(), Path::new(""), &mut BTreeMap::new(), &mut vec![])?;
        assert!(doc.write().contains(&format!("<category>{new}</category>")), "{old} {parts}");
    }
    Ok(())
}

#[test]
fn fs22_only_lamps_tyres_and_purchase_pallets() -> Result<()> {
    let dir = temp_dir("fs22_only_parts");
    let (root, data, old) = (dir.join("FS22_Parts"), dir.join("game/data"), dir.join("old/data"));
    let write = |path: PathBuf, text: &str| -> Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        Ok(fs::write(path, text)?)
    };
    let model = "<i3D><Files/><Materials/><Shapes/><Scene><TransformGroup name=\"a\" nodeId=\"1\"><TransformGroup name=\"b\" nodeId=\"2\"/></TransformGroup></Scene></i3D>";
    let lights = "shared/assets/lights/lizard";
    write(root.join("modDesc.xml"), r#"<modDesc descVersion="75"><storeItems><storeItem xmlFilename="v.xml"/><storeItem xmlFilename="multi.xml"/></storeItems><missionVehicles filename="missions.xml"/></modDesc>"#)?;
    write(root.join("missions.xml"), r#"<missionVehicles><mission type="mow_bale"/></missionVehicles>"#)?;
    write(root.join("v.xml"), r#"<vehicle type="trailer"><base><filename>v.i3d</filename></base>
        <sharedLight filename="own.xml"/><sharedLight filename="color.xml"/><sharedLight filename="$data/shared/assets/lights/lizard/side1_left.xml"/>
        <wheels><wheelConfigurations><wheelConfiguration><wheels><wheel filename="wheel.xml"/></wheels></wheelConfiguration></wheelConfigurations></wheels></vehicle>"#)?;
    write(root.join("multi.xml"), r#"<vehicle type="multipleItemPurchase"><storeData><category>pallets</category></storeData><base><filename>$data/objects/buyableBales/buyableBale.i3d</filename></base></vehicle>"#)?;
    write(root.join("v.i3d"), "<i3D><Scene/></i3D>")?;
    write(root.join("own.xml"), &format!(r#"<light><filename>$data/{lights}/only22.i3d</filename><rootNode node="0"/><defaultLight node="0|0" lightTypes="0"/></light>"#))?;
    write(root.join("color.xml"), &format!(r#"<light><filename>$data/{lights}/lampRed.i3d</filename><rootNode node="0"/><defaultLight node="0|0" lightTypes="0"/></light>"#))?;
    write(root.join("wheel.xml"), r#"<wheel><default><tire filename="$data/shared/wheels/tires/x/R15.i3d" nodeLeft="0|0" nodeRight="0|0"/></default></wheel>"#)?;
    write(old.join(lights).join("only22.i3d"), &model.replace("<Files/>", r#"<Files><File fileId="1" filename="$data/shared/lamp_normal.png"/></Files>"#))?;
    write(old.join("shared/lamp_normal.dds"), "DDS ")?;
    // Shared FS22 models also name textures relative to their own folder.
    write(old.join("shared/wheels/tires/x/R15.i3d"), &model.replace("<Files/>", r#"<Files><File fileId="1" filename="x_normal.png"/></Files>"#))?;
    write(old.join("shared/wheels/tires/x/x_normal.dds"), "DDS ")?;
    write(data.join(lights).join("lamp.i3d"), model)?;
    write(data.join(lights).join("lampRed.xml"), &format!(r#"<light><filename>$data/{lights}/lamp.i3d</filename><staticLightCompound/></light>"#))?;
    write(data.join(lights).join("side1.xml"), "<light/>")?;
    write(data.join("objects/multiPurchaseItem/multiPurchaseItem.i3d"), model)?;
    let dest = dir.join("FS25_Parts");
    let paths = PathConfig::with_data_dir(&data);
    Plan::scan(&root.join("modDesc.xml"))?.write(&dest, &paths, &old, false)?;
    let text = |name: &str| fs::read_to_string(dest.join(name)).unwrap();
    assert!(text("own.xml").contains(&format!("extraShared/{}/only22.i3d", &lights[7..])), "{}", text("own.xml"));
    assert!(dest.join(format!("extraShared/{}/only22.i3d", &lights[7..])).is_file());
    assert!(text("color.xml").contains("/lamp.i3d") && text("color.xml").contains("staticLightCompound"));
    assert!(text("wheel.xml").contains("extraShared/wheels/tires/x/R15.i3d"));
    assert!(dest.join("extraTextures/shared/wheels/tires/x/x_normal.dds").is_file());
    assert!(dest.join("extraTextures/shared/lamp_normal.dds").is_file());
    assert!(text("v.xml").contains("lizard/side1.xml"));
    assert!(text("multi.xml").contains("$data/objects/multiPurchaseItem/multiPurchaseItem.i3d"));
    assert!(!text("modDesc.xml").contains("missionVehicles") && !dest.join("missions.xml").exists());
    Ok(())
}

/// Findings of the user and the FS25 log from 23.12.2026.
#[test]
fn support_feet_upper_links_and_sounds() -> Result<()> {
    let mut scene = parse(
        r#"<i3D><Scene><Shape name="body" dynamic="true" compound="true" collisionMask="2109442"><Shape name="support" compoundChild="true" collisionMask="8450"/></Shape></Scene></i3D>"#,
    );
    vehicle::filters(&mut scene, true, false, &mut vec![])?;
    let foot = scene.iter_tag("Shape").nth(1).unwrap();
    assert_eq!(scene.get_raw(foot, "collisionFilterGroup"), Some("0x10004"));

    let dir = temp_dir("fourth_game_log");
    fs::write(
        dir.join("link.i3d"),
        r#"<i3D><Scene><Shape name="upperLinkDeutz" nodeId="1"><TransformGroup name="upperLinkDeutzHead" nodeId="2"><TransformGroup name="referencePoint" nodeId="3"/></TransformGroup><Shape name="scalePart" nodeId="4"><TransformGroup name="scalePartRef" nodeId="5"/></Shape></Shape></Scene></i3D>"#,
    )?;
    let mut xml = parse(r#"<vehicle><topArm filename="link.i3d"/></vehicle>"#);
    let mut changes = BTreeMap::new();
    dependencies::arms(&mut xml, &dir.canonicalize()?, &mut changes, &mut vec![])?;
    let arm = String::from_utf8(changes.remove(Path::new("link.xml")).expect("Oberlenker fehlt"))?;
    assert!(arm.contains(r#"<translation node="0>0" referenceNode="0>0|0"/>"#), "{arm}");
    assert!(xml.write().contains(r#"filename="link.xml""#));

    // A template FS25 no longer has becomes a plain sound if its file is still there.
    let (data, old) = (dir.join("data"), dir.join("old"));
    for root in [&data, &old] {
        fs::create_dir_all(root.join("sounds/tools"))?;
    }
    fs::write(data.join("sounds/tools/cut.ogg"), "")?;
    fs::write(data.join("sounds/soundTemplates.xml"), "<soundTemplates/>")?;
    fs::write(
        old.join("sounds/soundTemplates.xml"),
        r#"<soundTemplates><template name="treeCut" file="$data/sounds/tools/cut.wav" innerRadius="1.0"><volume indoor="0.4" outdoor="3.5"/><sourceRandomization file="$data/sounds/tools/gone.wav"/></template></soundTemplates>"#,
    )?;
    let mut xml = parse(r#"<vehicle><sound template="treeCut" linkNode="saw"/></vehicle>"#);
    vehicle_xml::renamed_sounds(&mut xml, &data, &old, &mut BTreeMap::new(), &mut vec![]);
    let n = xml.iter_tag("sound").next().unwrap();
    assert_eq!(xml.get_raw(n, "template"), None);
    assert_eq!(xml.get_raw(n, "file"), Some("$data/sounds/tools/cut.wav"));
    assert_eq!(xml.get_raw(n, "linkNode"), Some("saw"));
    assert!(xml.find(n, "volume").is_some() && xml.find(n, "sourceRandomization").is_none());
    Ok(())
}

/// The Bonsilage pallet of the Pallet Truck pack borrowed its name from FS22.
#[test]
fn shop_names_from_the_old_game_become_plain_text() -> Result<()> {
    let dir = temp_dir("old_shop_names");
    fs::create_dir_all(dir.join("objects/pallet"))?;
    fs::write(
        dir.join("objects/pallet/pallet.xml"),
        "<vehicle><storeData><name>$l10n_storeItem_known</name></storeData></vehicle>",
    )?;
    let meta = parse(r#"<modDesc><l10n><text name="storeItem_own"><en>Own</en></text></l10n></modDesc>"#);
    let l10n = dependencies::L10n::load(&meta, &dir)?;
    for (old, new) in [
        ("$l10n_storeItem_bonsilage", "Bonsilage"),
        ("$l10n_storeItem_bigBagSeeds", "Big Bag Seeds"),
        ("$l10n_storeItem_known", "$l10n_storeItem_known"),
        ("$l10n_storeItem_own", "$l10n_storeItem_own"),
        ("PN 100", "PN 100"),
    ] {
        let mut xml = parse(&format!("<vehicle><storeData><name>{old}</name></storeData></vehicle>"));
        l10n.shop_name(&mut xml, &dir, &mut vec![]);
        assert!(xml.write().contains(&format!("<name>{new}</name>")), "{old}: {}", xml.write());
    }
    Ok(())
}

/// The biogas plants of Landersum only bring an XML, their model belongs to FS22.
#[test]
fn buildings_with_a_scene_of_the_old_game_are_converted() -> Result<()> {
    let dir = temp_dir("building_of_the_old_game");
    fs::write(dir.join("modDesc.xml"), r#"<modDesc><storeItems><storeItem xmlFilename="a.xml"/><storeItem xmlFilename="b.xml"/></storeItems></modDesc>"#)?;
    let shop = |scene: &str| format!(r#"<placeable type="sellingStation"><base><filename>$data/{scene}</filename></base><sellingStation/></placeable>"#);
    fs::write(dir.join("a.xml"), shop("placeables/planET/bga.i3d"))?;
    fs::write(dir.join("b.xml"), shop("placeables/../../bga.i3d"))?;
    let plan = Plan::scan(&dir.join("modDesc.xml"))?;
    let target = Path::new("extraPlaceables").join("planET/bga.i3d");
    assert_eq!(plan.external.get(&target), Some(&Path::new("placeables").join("planET/bga.i3d")));
    assert!(plan.jobs[&target][0].kind == Kind::Building);
    assert_eq!((plan.jobs.len(), plan.errors.len()), (1, 1), "{:?}", plan.errors);
    Ok(())
}

/// Converts one unpacked mod: `BETTER_GE_FS22_MAP=folder BETTER_GE_OUT=new folder`.
/// `BETTER_GE_REMOVE="rye mustard"` chooses "None" for these plants, as the user can in the list.
#[test]
#[ignore = "needs an FS22 mod and both games"]
fn converts_one_mod() -> Result<()> {
    let (Some(src), Some(dest)) = (std::env::var_os("BETTER_GE_FS22_MAP"), std::env::var_os("BETTER_GE_OUT")) else {
        return Err("BETTER_GE_FS22_MAP and BETTER_GE_OUT".into());
    };
    let paths = PathConfig::default();
    let plan = Plan::scan(&PathBuf::from(src).join("modDesc.xml"))?;
    println!("{:?}", plan.dependencies);
    let remove = std::env::var("BETTER_GE_REMOVE").unwrap_or_default();
    let (tx, reviews) = std::sync::mpsc::channel::<maps::Review>();
    let mut asker = Asker::new(std::sync::mpsc::channel().0, true);
    asker.reviews = Some(tx);
    let list = remove.clone();
    let user = std::thread::spawn(move || {
        for mut review in reviews {
            for row in &mut review.proposal.rows {
                if row.kind == scene::map_upgrade::Kind::Plant && list.split(' ').any(|n| n == row.name) {
                    row.target = scene::map_upgrade::Target::Remove;
                }
            }
            let _ = review.reply.send(review.proposal);
        }
    });
    let ask = (!remove.is_empty()).then_some(&asker);
    plan.convert_to(&PathBuf::from(dest), &paths, &old_data(&paths), true, ask, Choice::Substitute, None)?;
    drop(asker);
    user.join().unwrap();
    Ok(())
}
