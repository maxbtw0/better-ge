//! cargo run --release -p scene --example make_t15
use scene::{Command, InsertKind, MapDocument, Primitive::*};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::path::Path::new("tests/T15_licht");
    std::fs::create_dir_all(dir)?;
    let ies = "IESNA:LM-63-2002\n[TEST] Better GE T15\nTILT=NONE\n1 1000 1 7 3 1 2 0 0 0\n1 1 10\n0 15 30 45 60 75 90\n0 45 90\n100 120 180 250 140 30 0\n100 90 60 30 5 0 0\n100 60 15 0 0 0 0\n";
    std::fs::write(dir.join("oval.ies"), ies)?;
    for (name, kind, rotation, extra) in [
        ("01_Sonne", "directional", "-28 -52 0", "numShadowMapSplits=\"4\" shadowMapSplitDistancesParameter=\"0.9\""),
        ("02_Spot", "spot", "-63 37 0", "coneAngle=\"98\" dropOff=\"3\""),
        ("03_Punkt", "point", "-90 0 0", ""),
        ("04_Streuung", "spot", "-63 37 0", "coneAngle=\"80\" dropOff=\"4\" scattering=\"true\" scatteringIntensity=\"1\" scatteringConeAngle=\"62\""),
        ("05_IES", "spot", "-90 0 0", "coneAngle=\"145\" dropOff=\"1\" iesProfileFileId=\"1\""),
    ] {
        let path = dir.join(format!("{name}.i3d"));
        let file = if kind == "spot" && extra.contains("iesProfile") { r#"<File fileId="1" filename="oval.ies"/>"# } else { "" };
        let pos = if file.is_empty() { "2.6 6 2.4" } else { "0 5 0" };
        let xml = format!(r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="{name}" version="1.6">
  <Asset><Export program="GIANTS Editor 64bit" version="10.0.14"/></Asset>
  <Files>{file}</Files>
  <Materials></Materials>
  <Shapes></Shapes>
  <Scene>
    <Camera name="persp" translation="0 6 12" rotation="-22 0 0" nodeId="1" fov="48" nearClip="0.1" farClip="1000"/>
    <Light name="sun" translation="{pos}" rotation="{rotation}" nodeId="2" type="{kind}" color="1 0.94 0.82" emitDiffuse="true" emitSpecular="true" castShadowMap="true" depthMapResolution="1024" range="14" {extra}/>
  </Scene>
</i3D>
"#);
        let mut map = MapDocument::from_document(i3dxml::Document::parse(&xml)?, None, Default::default());
        for (primitive, label, xyz, size) in [
            (Cube, "Boden", "0 -0.1 0", "22 0.2 18"),
            (Cube, "Wand", "0 2 -4.5", "19 4 0.2"),
            (Cube, "Pfeiler", "-2.6 1.4 0", "1.1 2.8 1.1"),
            (Sphere, "Kugel", "0 1 0", "2 2 2"),
            (Cylinder, "Zylinder", "2.6 0.85 0", "1.4 1.7 1.4"),
            (Cube, "Stufe", "-1.6 0.25 2.2", "1.6 0.5 0.7"),
            (Cone, "Kegel", "1.5 0.65 2", "1 1.3 1"),
        ] {
            let node = map.insert_object(InsertKind::Primitive(primitive))?;
            for (key, value) in [("name", label), ("translation", xyz), ("scale", size), ("castsShadows", "true"), ("receiveShadows", "true")] {
                map.execute(Command::SetAttribute { node, name: key.into(), value: Some(value.into()) })?;
            }
        }
        map.save(&path)?;
        let check = MapDocument::open(&path)?;
        assert!(check.find_by_name("persp").is_some() && check.find_by_name("Kugel").is_some());
    }
    Ok(())
}
