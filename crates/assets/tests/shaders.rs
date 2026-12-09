//! GIANTS-Shader-XMLs aus dem Basegame (nur lesen). Wird übersprungen, wenn das Basegame fehlt.
//! Schnelle Tests: Baum-Shader + Material-Auflösung an Baum-Materialien. Sweep über alle Shader: `-- --ignored`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use assets::shader_xml::{resolve, MaterialShaderInput, ParamType, ShaderFamily, ShaderXml};
use scene::{MapDocument, OpenOptions};

fn data_dir() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mapUS.i3d");
    let map = MapDocument::open_with(&p, OpenOptions { load_shapes: false, ..Default::default() }).ok()?;
    let shaders = map.resolve_path("$data/shaders/treeBranchShader.xml");
    if !shaders.is_file() {
        eprintln!("SKIP: Basegame fehlt ({})", shaders.display());
        return None;
    }
    shaders.parent()?.parent().map(Path::to_path_buf)
}

fn shader(data: &Path, name: &str) -> ShaderXml {
    ShaderXml::load(&data.join("shaders").join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn tree_shaders_parse() {
    let Some(data) = data_dir() else { return };
    let tb = shader(&data, "treeBranchShader.xml");
    let names: Vec<&str> = tb.variations.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["SEASONAL", "SEASONAL_FLOWERS", "ALPHA_MAP"]);
    assert_eq!(tb.defines(Some("SEASONAL")), ["SEASONAL"]);
    assert_eq!(tb.texture("mMaskMap").unwrap().group, "seasonal");
    assert_eq!(tb.texture("alphaMap").unwrap().default_filename.as_deref(), Some("$data/shared/default_alpha.png"));
    assert_eq!(tb.parameter("backfaceDiffuseScale").unwrap().default_floats(), [0.35, 0.0]);
    let alpha = tb.lod_levels[0].injection("ALPHA_FS").unwrap();
    assert!(alpha.contains("alpha = globals.gAlpha;"), "Alpha bei SEASONAL aus der Maske: {alpha}");

    let bb = shader(&data, "billboardSemiOctahedronShader.xml");
    let names: Vec<&str> = bb.variations.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["tree", "treeSeasonal", "treeSeasonalFlowers"]);
    assert_eq!(bb.parameter("atlasGridSize").unwrap().default_floats(), [8.0, 8.0]);
    assert_eq!(bb.parameter("alphaClamp").unwrap().default_floats(), [0.5]);
    assert_eq!(bb.parameter("aabbHalfExtent").unwrap().kind, ParamType::Float(3));
    assert!(bb.texture("billboardDepth").is_some());
    let lib = bb.lod_levels[0].injection("LIB_FUNCTION_VS").unwrap();
    assert!(lib.contains("normalVectorToHemiOctahedronUV"));
}

#[test]
fn oak_materials_resolve() {
    let Some(data) = data_dir() else { return };
    let path = data.join("maps/trees/oak/oak_stage05.i3d");
    let map = MapDocument::open_with(&path, OpenOptions { load_shapes: false, ..Default::default() }).unwrap();
    let mut seen = 0;
    for m in map.materials() {
        let Some(file) = m.custom_shader_file.and_then(|f| map.file(f)) else { continue };
        let xml = ShaderXml::load(&file.path).unwrap();
        let maps: Vec<(String, u32)> = m.custom_maps.iter().map(|c| (c.name.clone(), c.file_id)).collect();
        let r = resolve(&xml, &MaterialShaderInput { variation: m.custom_shader_variation.as_deref(), parameters: &m.custom_parameters, custom_maps: &maps, alpha_blending: m.alpha_blending });
        assert!(r.variation_known, "{}: {:?}", m.name, r.variation);
        assert!(r.unknown_parameters.is_empty() && r.unknown_maps.is_empty(), "{}: {:?} {:?}", m.name, r.unknown_parameters, r.unknown_maps);
        match (m.name.as_str(), ShaderFamily::from_filename(&file.filename)) {
            ("oakBranch_mat", ShaderFamily::TreeBranch) => {
                seen += 1;
                assert!(r.has_define("SEASONAL"));
                assert!(r.has_define("ALPHA_TESTED"), "CONFIG_DEFINES: SEASONAL → ALPHA_TESTED");
                assert_eq!(r.value("seasonalTintIntensity", [0.0; 4]), [0.1, 0.1, 0.2, 0.0], "Override");
                assert_eq!(r.param("backfaceDiffuseScale").unwrap().override_value, None);
                assert_eq!(r.value("backfaceDiffuseScale", [0.0; 4]), [0.35, 0.0, 0.0, 0.0], "Default");
                assert!(r.map("mMaskMap").unwrap().file_id.is_some());
            }
            ("oak_stage05LOD_mat", ShaderFamily::BillboardOctahedron) => {
                seen += 1;
                assert!(r.has_define("TREE") && r.has_define("ALPHA_TESTED"));
                assert_eq!(r.value("aabbCenter", [0.0; 4]), [0.131, 12.039, 0.438, 0.0]);
                assert_eq!(r.value("aabbHalfExtent", [0.0; 4]), [11.342, 13.259, 13.203, 0.0]);
                assert_eq!(r.value("atlasGridSize", [0.0; 4]), [8.0, 8.0, 0.0, 0.0], "Default (mehr Komponenten als float2)");
                for name in ["billboardDepth", "mMaskMap", "mSeasonalCurve"] {
                    assert!(r.map(name).unwrap().file_id.is_some(), "{name}");
                }
            }
            _ => {}
        }
    }
    assert_eq!(seen, 2);
}

/// ALPHA_MAP schneidet nur aus, wo CONFIG_DEFINES ALPHA_TESTED setzt: placeableShader ja (ohne Blending),
/// vertexPaintShader nein (Block auskommentiert, alphaMap = Überblendmaske der Malschichten).
#[test]
fn alpha_map_alpha_test_follows_config_defines() {
    let Some(data) = data_dir() else { return };
    let input = |v: &'static str, blend: bool| MaterialShaderInput { variation: Some(v), parameters: &[], custom_maps: &[], alpha_blending: blend };
    let placeable = shader(&data, "placeableShader.xml");
    assert!(resolve(&placeable, &input("alphaMap", false)).has_define("ALPHA_TESTED"));
    assert!(!resolve(&placeable, &input("alphaMap", true)).has_define("ALPHA_TESTED"));
    assert!(!resolve(&placeable, &input("customParallax", false)).has_define("ALPHA_TESTED"));
    let vp = shader(&data, "vertexPaintShader.xml");
    let r = resolve(&vp, &input("alphaNoise_customParallax_alphaMap", false));
    assert!(r.has_define("ALPHA_MAP") && !r.has_define("ALPHA_TESTED"));
}

#[test]
#[ignore = "Sweep über alle Shader-XMLs des Basegames"]
fn basegame_shader_sweep() {
    let Some(data) = data_dir() else { return };
    let game = data.parent().unwrap().to_path_buf();
    let mut files = Vec::new();
    let mut stack = vec![game.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) {
                files.push(p);
            }
        }
    }
    let (mut shaders, mut params, mut textures, mut variations, mut injections, mut unknown, mut undeclared) = (0, 0, 0, 0, 0, 0, 0);
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let mut failed = Vec::new();
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        // nur Dateien mit <CustomShader>-Wurzel
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]).into_owned();
        if !head.contains("<CustomShader") {
            continue;
        }
        match ShaderXml::from_bytes(&bytes) {
            Ok(s) => {
                shaders += 1;
                params += s.parameters.len();
                textures += s.textures.len();
                variations += s.variations.len();
                injections += s.lod_levels.iter().map(|l| l.code_injections.len()).sum::<usize>();
                unknown += s.unknown.len();
                for p in &s.parameters {
                    *types.entry(p.kind.name()).or_default() += 1;
                    assert!(!p.name.is_empty(), "{}", f.display());
                }
                // Gruppen ohne <Group>-Eintrag (kein Define) kommen vor, z. B. `detail` in backgroundTerrainShader:
                // sie schalten nur Parameter/Texturen frei.
                for v in &s.variations {
                    undeclared += v.groups.iter().filter(|g| *g != "base" && !s.groups.iter().any(|x| &x.name == *g)).count();
                }
                assert!(!s.lod_levels.is_empty(), "{}", f.display());
            }
            Err(e) => failed.push(format!("{}: {e}", f.display())),
        }
    }
    eprintln!(
        "{shaders} Shader-XMLs: {params} Parameter {types:?}, {textures} Texturen, {variations} Varianten, {injections} Code-Injektionen, {unknown} unbekannte Elemente, {undeclared} Varianten-Gruppen ohne Define"
    );
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(shaders >= 70, "{shaders}");
    assert_eq!(unknown, 0, "alle Elemente des Basegames sind modelliert");
}
