//! Erzeugt tests/T26_navmesh/FS25_betterGE_navMeshTest: Schweinestall mit Navigationsmeshes aus Better GE.
//! - zwei sichtbare Hindernisse im Stall (Mittelblock, Eckblock), ohne Kollision,
//! - Stall 1: Maske 2, die Hindernisse zählen nicht, Tiere laufen hindurch,
//! - Stall 2: Maske fe, Tiere müssen außen herum.
//!
//! In den `navigationMesh_*.i3d` liegt jede Quelle auf einem eigenen Bit, damit man Masken ausprobieren kann (Bit 0 bleibt frei, `fe` ist alles).
//! Protokoll: docs/ge-tests.md (T26). Aufruf (Repo-Root): cargo run --release -p scene --example make_t26
use std::path::Path;

use scene::glam::Vec3;
use scene::insert::{InsertKind, Primitive};
use scene::navmesh::{Animal, BASEGAME_MASK, Params, Sources};
use scene::{Command, MapDocument, NodeId, Transform};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const BARN: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/placeables/brandless/animalHusbandries/pigBarn";
const MOD: &str = "FS25_betterGE_navMeshTest";
const FLOOR: f32 = 0.12;
const HEIGHT: f32 = 1.0;
/// Name, Bit, Farbe, x von/bis, z von/bis. Beide stehen an der Rückwand.
const OBSTACLES: [(&str, u32, &str, [f32; 2], [f32; 2]); 2] = [
    ("obstacleCenter", 4, "1 0.2 0 1", [-1.0, 1.0], [-3.8, -1.6]),
    ("obstacleCorner", 8, "0 0.3 1 1", [4.0, 7.5], [-3.8, -1.6]),
];

fn swap(s: String, from: &str, to: &str) -> Result<String> {
    if s.contains(from) {
        Ok(s.replace(from, to))
    } else {
        Err(format!("nicht gefunden: {from}").into())
    }
}

fn set(map: &mut MapDocument, node: NodeId, name: &str, value: impl Into<String>) -> Result<()> {
    map.execute(Command::SetAttribute { node, name: name.into(), value: Some(value.into()) })?;
    Ok(())
}

fn add_obstacles(map: &mut MapDocument, parent: Option<NodeId>, mask: bool) -> Result<()> {
    for (name, bit, color, x, z) in OBSTACLES {
        let doc = map.document();
        let section = doc.find(doc.root(), "Materials").ok_or("Materials fehlt")?;
        let id = map.next_material_id();
        let attrs = [("name", name.to_string()), ("materialId", id.to_string()), ("diffuseColor", color.to_string())];
        let attrs = attrs.map(|(k, v)| (k.to_string(), v)).to_vec();
        map.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs })?;

        let node = map.insert_object(InsertKind::Primitive(Primitive::Cube))?;
        let size = map.mesh(node).ok_or("Mesh fehlt")?.positions.iter().fold(0.0f32, |m, p| m.max(p[0].abs().max(p[1].abs())));
        assert_eq!(size, 0.5, "Einheitswürfel um den Ursprung");
        let translation = Vec3::new((x[0] + x[1]) / 2.0, FLOOR + HEIGHT / 2.0, (z[0] + z[1]) / 2.0);
        let scale = Vec3::new(x[1] - x[0], HEIGHT, z[1] - z[0]);
        map.execute(Command::SetTransform { node, transform: Transform { translation, scale, ..map.local_transform(node) } })?;
        map.execute(Command::Rename { node, name: name.into() })?;
        set(map, node, "materialIds", id.to_string())?;
        if mask {
            set(map, node, "buildNavMeshMask", format!("{bit:#x}"))?;
        }
        if parent.is_some() {
            map.execute(Command::MoveNode { node, new_parent: parent, index: None, keep_world: true })?;
        }
    }
    Ok(())
}

fn navigation(out: &Path, name: &str, mask: u32) -> Result<()> {
    let mut map = MapDocument::open(Path::new(BARN).join("navigationMesh.i3d"))?;
    let target = map.find_nodes(|n| map.tag(n) == "NavigationMesh")[0];
    let floor = map.find_nodes(|n| map.tag(n) == "Shape")[0];
    map.execute(Command::Rename { node: floor, name: "floor".into() })?;
    set(&mut map, floor, "buildNavMeshMask", "0x2")?;
    add_obstacles(&mut map, None, true)?;
    let area = |m: &shapes::NavMesh| {
        let p = |i: u16| m.vertices[i as usize];
        let ring = |v: &[u16]| (0..v.len()).map(|i| (p(v[i]), p(v[(i + 1) % v.len()]))).map(|(a, b)| a[0] * b[2] - b[0] * a[2]).sum::<f32>().abs() / 2.0;
        m.polys.iter().map(|p| ring(&p.vertices)).sum::<f32>()
    };
    let original = area(map.navmesh(target).ok_or("Original fehlt")?);
    // Schwein wie im Spiel. Bereiche ab 8 m², damit die Oberseiten der Blöcke wegfallen, der Boden aber bleibt
    let params = Animal::find("PIG").ok_or("Vorlage")?.params(Params { min_region_size: 8.0, ..Params::default() });
    let mesh = map.navmesh_geometry(&Sources { mask, terrain: None, roots: vec![] }, Some(target))?.build(&params)?;
    map.set_navmesh(Some(target), "", &params, &mesh)?;
    map.save(out.join(name))?;
    println!("{name}: Maske {mask:x}, {} Polygone, {:.1} m² (Basegame {original:.1} m²)", mesh.polys.len(), mesh.area());
    Ok(())
}

fn main() -> Result<()> {
    let root = Path::new("tests/T26_navmesh").join(MOD);
    if root.exists() {
        return Err(format!("{} existiert bereits – nicht überschreiben", root.display()).into());
    }
    std::fs::create_dir_all(&root)?;
    let mut barn = MapDocument::open(Path::new(BARN).join("pigBarn.i3d"))?;
    let parent = barn.find_by_name("pigBarn").ok_or("pigBarn fehlt")?;
    // Am Ende der Gruppe, die Indexpfade der XML bleiben gültig
    add_obstacles(&mut barn, Some(parent), false)?;
    barn.save(root.join("pigBarn.i3d"))?;

    let source = std::fs::read_to_string(Path::new(BARN).join("pigBarn.xml"))?;
    for (k, mask) in [(1, 2), (2, BASEGAME_MASK)] {
        let nav = format!("navigationMesh_{k}.i3d");
        navigation(&root, &nav, mask)?;
        let mut x = source.clone();
        for (from, to) in [
            ("$l10n_storeItem_animalBarnPigMedium", format!("$l10n_betterGE_barn{k}")),
            ("<price>67000</price>", "<price>1000</price>".into()),
            ("$data/placeables/brandless/animalHusbandries/pigBarn/pigBarn.i3d", "pigBarn.i3d".into()),
            ("$data/placeables/brandless/animalHusbandries/pigBarn/navigationMesh.i3d", nav),
            ("../../../../../shared/xml/schema/placeable.xsd", "https://validation.gdn.giants-software.com/xml/fs25/placeable.xsd".into()),
        ] {
            x = swap(x, from, &to)?;
        }
        std::fs::write(root.join(format!("barn{k}.xml")), x)?;
    }
    std::fs::copy(Path::new(BARN).join("store_pigBarn.dds"), root.join("icon_navMeshTest.dds"))?;
    std::fs::write(root.join("modDesc.xml"), MOD_DESC)?;
    println!("{} geschrieben", root.display());
    Ok(())
}

const MOD_DESC: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="no" ?>
<modDesc descVersion="100" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="https://validation.gdn.giants-software.com/xml/fs25/modDesc.xsd">
    <author>Better GE</author>
    <version>1.0.0.0</version>
    <title>
        <en>Better GE navigation mesh test</en>
        <de>Better GE Test Navigationsmesh</de>
    </title>
    <description>
        <en><![CDATA[Two pig barns with navigation meshes built by Better GE. Barn 1: pigs walk through the blocks. Barn 2: pigs walk around them.]]></en>
        <de><![CDATA[Zwei Schweineställe mit Navigationsmeshes aus Better GE. Stall 1: Schweine laufen durch die Blöcke. Stall 2: Schweine laufen außen herum.]]></de>
    </description>
    <iconFilename>icon_navMeshTest.png</iconFilename>
    <multiplayer supported="true"/>
    <storeItems>
        <storeItem xmlFilename="barn1.xml"/>
        <storeItem xmlFilename="barn2.xml"/>
    </storeItems>
    <l10n>
        <text name="betterGE_barn1">
            <en>Better GE nav mesh 1: ignores blocks</en>
            <de>Better GE Navmesh 1: durch die Blöcke</de>
        </text>
        <text name="betterGE_barn2">
            <en>Better GE nav mesh 2: around blocks</en>
            <de>Better GE Navmesh 2: um die Blöcke</de>
        </text>
    </l10n>
</modDesc>
"#;
