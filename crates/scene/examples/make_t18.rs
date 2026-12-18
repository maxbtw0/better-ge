//! Erzeugt tests/T18_mod_collision/FS25_betterGE_gardenShed: Minimod mit der Basegame-Gartenhütte `gardenShed01`,
//! deren Kollision durch ein neues, von Better GE gekochtes Mesh ersetzt ist (Preset „PLACEABLE_BUILDING“).
//! Erwartung in-game: Hütte im Shop (Deko), platzierbar, Spieler läuft nicht hindurch, keine Warnungen im log.txt.
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t18
use std::path::Path;

use scene::glam;
use scene::insert::PrimitiveMesh;
use scene::{Command, MapDocument};
use shapes::{Entity, MeshTrailer};

const SRC: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/placeables/brandless/gardenSheds/level01";
const MOD: &str = "FS25_betterGE_gardenShed";
/// Preset PLACEABLE_BUILDING aus GEs collisionFlags (siehe `scene::collision`).
const GROUP: &str = "0x1034";
const MASK: &str = "0xfffffbff";
const TEXTURES: [&str; 5] =
    ["gardenShed01_diffuse.dds", "gardenShed01_normal.dds", "gardenShed01_specular.dds", "glass_diffuse.dds", "glass_specular.dds"];

/// Satteldach-Körper der Hütte (Wände ohne Dachüberstand, First entlang Z), flache Flächennormalen.
fn shed_collision() -> PrimitiveMesh {
    let (x, zf, zb, eave, ridge) = (0.972f32, 0.999f32, -0.994f32, 2.112f32, 2.506f32);
    let gable = |z: f32| vec![[-x, 0.0, z], [x, 0.0, z], [x, eave, z], [0.0, ridge, z], [-x, eave, z]];
    let faces: Vec<Vec<[f32; 3]>> = vec![
        gable(zf),
        gable(zb),
        vec![[x, 0.0, zf], [x, 0.0, zb], [x, eave, zb], [x, eave, zf]],
        vec![[-x, 0.0, zf], [-x, 0.0, zb], [-x, eave, zb], [-x, eave, zf]],
        vec![[x, eave, zf], [x, eave, zb], [0.0, ridge, zb], [0.0, ridge, zf]],
        vec![[-x, eave, zf], [-x, eave, zb], [0.0, ridge, zb], [0.0, ridge, zf]],
        vec![[-x, 0.0, zf], [x, 0.0, zf], [x, 0.0, zb], [-x, 0.0, zb]],
    ];
    let center = glam::Vec3::new(0.0, ridge * 0.5, (zf + zb) * 0.5);
    let mut m = PrimitiveMesh::default();
    for mut f in faces {
        let p: Vec<glam::Vec3> = f.iter().map(|&v| v.into()).collect();
        let mut n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
        let mid = p.iter().copied().sum::<glam::Vec3>() / p.len() as f32;
        if n.dot(mid - center) < 0.0 {
            f.reverse();
            n = -n;
        }
        let base = m.positions.len() as u32;
        for v in &f {
            m.positions.push(*v);
            m.normals.push(n.into());
            m.uvs.push([0.0, 0.0]);
            m.tangents.push([1.0, 0.0, 0.0, 1.0]);
        }
        for i in 1..f.len() as u32 - 1 {
            m.indices.extend([base, base + i, base + i + 1]);
        }
    }
    m
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new("tests/T18_mod_collision");
    let out = root.join(MOD);
    if root.exists() {
        return Err(format!("{} existiert bereits – nicht überschreiben", root.display()).into());
    }
    let src = Path::new(SRC);
    std::fs::create_dir_all(out.join("textures"))?;
    for t in TEXTURES {
        std::fs::copy(src.join(t), out.join("textures").join(t))?;
    }
    std::fs::copy(src.join("store_gardenShed01.dds"), out.join("store_gardenShed.dds"))?;
    std::fs::copy(src.join("store_gardenShed01.dds"), out.join("icon_gardenShed.dds"))?;

    // Eigene Texturen lokal, gemeinsame ($data/shared, $data/maps) bleiben Basegame-Verweise.
    let i3d = std::fs::read_to_string(src.join("gardenShed01.i3d"))?.replace("$data/placeables/brandless/gardenSheds/level01/", "textures/");
    let tmp = root.join("source");
    std::fs::create_dir_all(&tmp)?;
    std::fs::write(tmp.join("gardenShed.i3d"), i3d.replace("gardenShed01.i3d.shapes", "gardenShed.i3d.shapes"))?;
    std::fs::copy(src.join("gardenShed01.i3d.shapes"), tmp.join("gardenShed.i3d.shapes"))?;

    let mut map = MapDocument::open(tmp.join("gardenShed.i3d"))?;
    let node = map.find_by_name("collision").ok_or("Node „collision“ fehlt")?;
    let shape_id: u32 = map.attr(node, "shapeId").ok_or("shapeId fehlt")?.parse()?;
    let version = map.shapes_version();
    let mesh = shed_collision().to_mesh("collisionShape", shape_id, version);
    assert!(matches!(&mesh.trailer, MeshTrailer::Attachments(a) if a.is_empty()));
    map.set_shape_entity(shape_id, Some(Entity::Mesh(mesh)))?;
    for (name, value) in [("collisionFilterGroup", GROUP), ("collisionFilterMask", MASK)] {
        map.execute(Command::SetAttribute { node, name: name.into(), value: Some(value.into()) })?;
    }
    let report = map.save(out.join("gardenShed.i3d"))?;
    println!("gekocht: {} tm + {} cm", report.cooked.triangle_meshes, report.cooked.convex_hulls);
    std::fs::remove_dir_all(&tmp)?;

    let placeable = std::fs::read_to_string(src.join("gardenShed01.xml"))?
        .replace("$l10n_storeItem_gardenShed01", "$l10n_storeItem_betterGE_gardenShed")
        .replace("$data/placeables/brandless/gardenSheds/level01/store_gardenShed01.dds", "store_gardenShed.dds")
        .replace("$data/placeables/brandless/gardenSheds/level01/gardenShed01.i3d", "gardenShed.i3d")
        .replace("../../../../../shared/xml/schema/placeable.xsd", "https://validation.gdn.giants-software.com/xml/fs25/placeable.xsd");
    std::fs::write(out.join("gardenShed.xml"), placeable)?;
    std::fs::write(out.join("modDesc.xml"), MOD_DESC)?;
    println!("{} geschrieben", out.display());
    Ok(())
}

const MOD_DESC: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="no" ?>
<modDesc descVersion="100" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="https://validation.gdn.giants-software.com/xml/fs25/modDesc.xsd">
    <author>Better GE</author>
    <version>1.0.0.0</version>
    <title>
        <en>Garden Shed (Better GE collision test)</en>
        <de>Gartenhütte (Better-GE-Kollisionstest)</de>
    </title>
    <description>
        <en><![CDATA[Basegame garden shed with a new collision mesh cooked by Better GE (collision preset PLACEABLE_BUILDING).]]></en>
        <de><![CDATA[Basegame-Gartenhütte mit neuem, von Better GE gekochtem Kollisionsmesh (Kollisions-Preset PLACEABLE_BUILDING).]]></de>
    </description>
    <iconFilename>icon_gardenShed.png</iconFilename>
    <multiplayer supported="true"/>
    <storeItems>
        <storeItem xmlFilename="gardenShed.xml"/>
    </storeItems>
    <l10n>
        <text name="storeItem_betterGE_gardenShed">
            <en>Garden Shed (Better GE)</en>
            <de>Gartenhütte (Better GE)</de>
        </text>
    </l10n>
</modDesc>
"#;
