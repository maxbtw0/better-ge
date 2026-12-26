//! Hilfen für die Integrationstests.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

#[allow(unused_imports)]
pub use bridge::testing::unchanged_return as simulate;

pub fn vario() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/vario700/vario700.i3d");
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("samples/vario700 fehlt – Test übersprungen");
        None
    }
}

/// `blender.exe` für die Tests: Umgebungsvariable `BGE_BLENDER`, sonst die neueste gefundene Installation.
pub fn blender() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BGE_BLENDER") {
        return Some(p.into());
    }
    let game = Path::new(scene::paths::DEFAULT_GAME_DIR);
    let found = bridge::blender::installations(None, Some(game)).into_iter().next().map(|i| i.exe);
    if found.is_none() {
        eprintln!("kein Blender gefunden – übersprungen");
    }
    found
}

pub fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bge-bridge-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Map mit allen Objekttypen: Lichter (Punkt, Spot mit Kind-Licht, Richtung), Kameras, Splines (kubisch offen und
/// geschlossen, linear), Mesh, gewichteter Skin mit Bones, Navigationsmesh, Audioquelle, Note, ReferenceNode,
/// Benutzerattribute und Instanz-Parameter. Gespeichert in einem Temp-Ordner.
pub fn all_types(name: &str) -> (scene::MapDocument, PathBuf) {
    use shapes::{Entity, ShapesFile, Skin, Spline, SplineKind};
    let xml = r##"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="alle" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Files>
  </Files>
  <Materials>
    <Material name="grau" materialId="1" diffuseColor="0.5 0.5 0.5 1"/>
    <Material name="rot" materialId="2" diffuseColor="0.8 0.1 0.1 1"/>
  </Materials>
  <Shapes externalShapesFile="alle.i3d.shapes">
  </Shapes>
  <Scene>
    <TransformGroup name="gruppe" translation="10 2 -5" rotation="0 35 0" nodeId="10">
      <Light name="punkt" translation="1 2 3" nodeId="11" type="point" color="0.85 0.85 1" emitDiffuse="true" emitSpecular="true" range="7" clipDistance="75"/>
      <Light name="spot" translation="0 3 0" rotation="-70 12.5 0" nodeId="12" type="spot" color="0.31 0.14 0" emitDiffuse="true" emitSpecular="false" castShadowMap="true" depthMapBias="0.001" depthMapSlopeScaleBias="2" depthMapSlopeClamp="0.02" depthMapResolution="512" shadowFarDistance="80" shadowExtrusionDistance="200" softShadowsLightSize="0.01" softShadowsLightDistance="15" softShadowsDepthBiasFactor="5" softShadowsMaxPenumbraSize="0.5" scattering="true" scatteringIntensity="0.8" scatteringConeAngle="90" range="18" coneAngle="115" dropOff="12" weatherRequiredMask="64">
        <Light name="real" translation="0 0 -1" nodeId="13" type="point" color="2.5 2 1" emitDiffuse="true" emitSpecular="true" range="2.5"/>
      </Light>
    </TransformGroup>
    <Light name="sonne" rotation="-47.2604 -28.1861 0" nodeId="14" type="directional" color="1 0.9 0.8" emitDiffuse="true" emitSpecular="true" range="500"/>
    <Camera name="kamera" translation="0 5 10" rotation="-20 0 0" nodeId="15" fov="54.4322" nearClip="0.1" farClip="5000"/>
    <Camera name="weit" nodeId="16" fov="180" nearClip="0.3" farClip="559.864" orthographicHeight="25"/>
    <Shape name="offen" translation="5 0 5" nodeId="17" shapeId="1" castsShadows="false" receiveShadows="false" distanceBlending="false"/>
    <Shape name="ring" nodeId="18" shapeId="2" castsShadows="false" receiveShadows="false"/>
    <Shape name="gerade" nodeId="19" shapeId="3" castsShadows="false" receiveShadows="false"/>
    <Shape name="wuerfel" translation="0 1 0" nodeId="20" shapeId="4" static="true" castsShadows="true" receiveShadows="true" materialIds="1"/>
    <TransformGroup name="skelett" nodeId="21">
      <TransformGroup name="knochen1" nodeId="22"/>
      <TransformGroup name="knochen2" translation="0 0.5 0" nodeId="23"/>
      <Shape name="haut" nodeId="24" shapeId="5" skinBindNodeIds="22 23" castsShadows="true" receiveShadows="true" materialIds="2"/>
    </TransformGroup>
    <NavigationMesh name="navi" translation="-2 0 1" nodeId="25" shapeId="6"/>
    <AudioSource name="bach" nodeId="26" range="24" innerRange="16" volume="1" loops="0" audioGroup="ENVIRONMENT"/>
    <Note name="notiz" nodeId="27" text="feld01&#xA;3.03 ha" color="4278190080" fixedSize="true"/>
    <ReferenceNode name="referenz" nodeId="28" referenceId="7"/>
  </Scene>
  <PerInstanceMaterialParameters>
    <PerInstanceMaterialParameter nodeId="20">
      <CustomParameter materialIndex="0" name="colorScale" value="0.2 0.3 0.4 "/>
    </PerInstanceMaterialParameter>
  </PerInstanceMaterialParameters>
  <UserAttributes>
    <UserAttribute nodeId="17">
      <Attribute name="direction" type="integer" value="3"/>
      <Attribute name="isClosed" type="boolean" value="false"/>
      <Attribute name="onCreate" type="scriptCallback" value="Mod.onCreate"/>
      <Attribute name="speed" type="float" value="12.50"/>
    </UserAttribute>
  </UserAttributes>
</i3D>
"##;
    let dir = temp_dir(name);
    let path = dir.join("alle.i3d");
    std::fs::write(&path, xml).unwrap();
    let mut f = ShapesFile::new(10, 1);
    let spline = |id, kind, flags1, points: &[[f32; 3]]| {
        Entity::Spline(Spline { kind, name: format!("spline{id}"), id, flags1, points: points.to_vec(), flags2: Some(0), tail: vec![] })
    };
    f.entities.push(spline(1, SplineKind::Cubic, 0, &[[0.0, 0.0, 0.0], [20.0, 1.0, 80.0], [100.0, 0.5, 0.1]]));
    f.entities.push(spline(2, SplineKind::Cubic, 1, &[[0.0, 0.0, 0.0], [60.0, 0.0, 0.0], [60.0, 3.0, 40.0], [0.0, 0.0, 40.0], [-9.0, 0.0, 20.0]]));
    f.entities.push(spline(3, SplineKind::Linear, 0, &[[0.0, 0.0, 0.0], [30.0, 0.0, 40.0], [30.1, 0.0, 100.0]]));
    f.entities.push(Entity::Mesh(scene::Primitive::Cube.geometry().to_mesh("cubeShape", 4, 10)));
    let mut skin = scene::Primitive::Cylinder.geometry().to_mesh("hautShape", 5, 10);
    let up = |p: &[f32; 3]| if p[1] > 0.0 { 0.75 } else { 0.25 };
    skin.skin = Some(Skin::Weighted {
        weights: skin.positions.iter().map(|p| if up(p) > 0.5 { [0.75, 0.25, 0.0, 0.0] } else { [0.75, 0.25, 0.0, 0.0] }).collect(),
        bone_indices: skin.positions.iter().map(|p| if up(p) > 0.5 { [1, 0, 0, 0] } else { [0, 1, 0, 0] }).collect(),
    });
    skin.sync_options();
    f.entities.push(Entity::Mesh(skin));
    f.entities.push(Entity::NavMesh(shapes::NavMesh {
        name: "navi".into(),
        id: 6,
        cell_size: 0.1,
        cell_height: 0.1,
        bb_min: [0.0; 3],
        bb_max: [1.0, 0.0, 1.0],
        vertices: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        polys: vec![shapes::NavPoly { vertices: vec![0, 2, 1], neighbours: vec![0xffff; 3] }],
        tail: vec![],
    }));
    f.save(dir.join("alle.i3d.shapes")).unwrap();
    (scene::MapDocument::open(&path).unwrap(), path)
}

/// uid eines Objekts im Paket.
pub fn uid(map: &scene::MapDocument, name: &str) -> String {
    bridge::export::node_uid(map.find_by_name(name).unwrap_or_else(|| panic!("{name}")))
}
