//! Erzeugt tests/T22_mod_dynamic/FS25_betterGE_dynamicTest: Minimod für bewegliche Kollisionen im Spiel.
//! - BigBag-Palette mit einem einzigen neuen Kollisionskörper (Dynamic),
//! - Doppelpalette: der zweite Sack hat nur über sein Verbindungskind eine Kollision,
//! - Geräteschuppen `toolShed01` mit Türen (Kinematic) und Trigger.
//! Alle `tm`/`cm` sind entfernt und von Better GE neu gekocht. Protokoll: docs/ge-tests.md (T22).
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t22
use std::path::Path;

use scene::glam::Vec3;
use scene::insert::PrimitiveMesh;
use scene::MapDocument;
use shapes::{Entity, MeshTrailer};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const DATA: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data";
const MOD: &str = "FS25_betterGE_dynamicTest";
const LIME: &str = "$data/objects/bigBagPallet/lime/bigBagPallet_lime.xml";
/// Abstand der beiden Säcke der Doppelpalette.
const SECOND: f32 = 1.5;

fn cuboid(min: Vec3, max: Vec3) -> PrimitiveMesh {
    let mut m = PrimitiveMesh::default();
    for axis in 0..3 {
        for side in [-1.0f32, 1.0] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut n = Vec3::ZERO;
            n[axis] = side;
            let base = m.positions.len() as u32;
            let corners = if side > 0.0 { [(0, 0), (1, 0), (1, 1), (0, 1)] } else { [(0, 0), (0, 1), (1, 1), (1, 0)] };
            for (a, b) in corners {
                let mut p = if side > 0.0 { max } else { min };
                p[u] = if a == 0 { min[u] } else { max[u] };
                p[v] = if b == 0 { min[v] } else { max[v] };
                m.positions.push(p.into());
                m.normals.push(n.into());
                m.uvs.push([a as f32, b as f32]);
                m.tangents.push([1.0, 0.0, 0.0, 1.0]);
            }
            m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    m
}

/// `replace`, das eine fehlende Stelle meldet.
fn swap(s: String, from: &str, to: &str) -> Result<String> {
    if s.contains(from) {
        Ok(s.replace(from, to))
    } else {
        Err(format!("nicht gefunden: {from}").into())
    }
}

/// i3d kopieren (Text über `edit` geändert), alle Kollisionsdaten entfernen, neu kochen, speichern.
fn cook(src: &str, tmp: &Path, out: &Path, edit: impl Fn(String) -> Result<String>, bodies: impl Fn(&mut MapDocument) -> Result<()>) -> Result<()> {
    let src = Path::new(DATA).join(src);
    let name = src.file_name().ok_or("Dateiname")?;
    std::fs::create_dir_all(tmp)?;
    let local = tmp.join(name);
    std::fs::write(&local, edit(std::fs::read_to_string(&src)?)?)?;
    std::fs::copy(src.with_extension("i3d.shapes"), local.with_extension("i3d.shapes"))?;
    let mut map = MapDocument::open(&local)?;
    for e in &mut map.shapes_mut().ok_or("keine Shapes")?.entities {
        if let Entity::Mesh(m) = e {
            if let MeshTrailer::Attachments(a) = &mut m.trailer {
                a.clear();
            }
        }
    }
    bodies(&mut map)?;
    let report = map.save(out)?;
    println!("{}: {} tm + {} cm", out.display(), report.cooked.triangle_meshes, report.cooked.convex_hulls);
    std::fs::remove_dir_all(tmp)?;
    Ok(())
}

fn set_box(map: &mut MapDocument, id: u32, name: &str, min: Vec3, max: Vec3) -> Result<()> {
    let version = map.shapes_version();
    map.set_shape_entity(id, Some(Entity::Mesh(cuboid(min, max).to_mesh(name, id, version))))?;
    Ok(())
}

fn pallet(out: &Path, tmp: &Path, name: &str, double: bool) -> Result<()> {
    let bounds = std::cell::Cell::new((Vec3::ZERO, Vec3::ZERO));
    let edit = |s: String| {
        let line = |tag: &str| -> Result<String> { Ok(s.lines().find(|l| l.contains(tag)).ok_or(format!("Zeile {tag}"))?.to_string()) };
        let (first, second) = (line("name=\"floorCollision01\"")?, line("name=\"floorCollision02\"")?);
        let fertilizer = line("name=\"fertilizer_mat\"")?;
        let child = swap(swap(first.clone(), "density=\"0.5\"", "density=\"0.1\"")?, "floorCollision01", "secondBagCollision")?;
        let visual = format!(
            "        <Shape name=\"secondBag_vis\" translation=\"{SECOND} 0 0\" shapeId=\"7\" castsShadows=\"true\" receiveShadows=\"true\" materialIds=\"7\" nodeId=\"40\"/>"
        );
        let s = swap(s.clone(), &format!("{second}\n"), "").or_else(|_| swap(s.clone(), &format!("{second}\r\n"), ""))?;
        if double {
            swap(swap(s, &first, &child)?, &fertilizer, &format!("{fertilizer}\n{visual}"))
        } else {
            swap(s, &first, "")
        }
    };
    let bodies = |map: &mut MapDocument| {
        let vis = map.find_by_name("bigBagPallet_vis").ok_or("bigBagPallet_vis fehlt")?;
        let mesh = map.mesh(vis).ok_or("Mesh fehlt")?;
        let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
        for p in &mesh.positions {
            min = min.min(Vec3::from(*p));
            max = max.max(Vec3::from(*p));
        }
        bounds.set((min, max));
        set_box(map, 1, "bodyShape", min, max)?;
        if double {
            let shift = Vec3::X * SECOND;
            set_box(map, 17, "secondBagCollisionShape", min + shift, max + shift)?;
        }
        Ok(())
    };
    cook("objects/bigBagPallet/bigBagPallet.i3d", tmp, &out.join(format!("{name}.i3d")), edit, bodies)?;
    println!("  Sack {:?}", bounds.get());

    let mut x = std::fs::read_to_string(Path::new(DATA).join("objects/bigBagPallet/bigBagPallet.xml"))?;
    let title = if double { "$l10n_betterGE_double" } else { "$l10n_betterGE_single" };
    for (from, to) in [
        ("$l10n_shopItem_bigBag", title),
        ("$data/objects/bigBagPallet/bigBagPallet.i3d", &format!("{name}.i3d")),
        ("wheat fertilizer oat lime pigFood roadSalt seeds", "lime"),
        ("startFillType=\"wheat\"", "startFillType=\"lime\""),
        ("$data/store/store_empty.png", "$data/objects/bigBagPallet/lime/store_bigBagPallet_lime.png"),
        ("../../../shared/xml/schema/vehicle.xsd", "https://validation.gdn.giants-software.com/xml/fs25/vehicle.xsd"),
    ] {
        x = swap(x, from, to)?;
    }
    // Füllmenge wie der Standard-Kalk (dessen XML überschreibt die 1000 l der Grundpalette), je Sack 2000 l
    let liters = if double { "4000" } else { "2000" };
    x = swap(x, "capacity=\"1000\"", &format!("capacity=\"{liters}\""))?;
    x = swap(x, "startFillLevel=\"1000\"", &format!("startFillLevel=\"{liters}\""))?;
    if double {
        // Das Spiel deckelt die Gesamtmasse auf maxMass (Vehicle:updateMass): zwei Säcke, doppelte Masse
        x = swap(x, "maxMass=\"850\"", "maxMass=\"1700\"")?;
        x = swap(x, "mass=\"150\"", "mass=\"300\"")?;
        // Schwerpunkt aus den gekochten Daten statt aus der XML
        x = swap(x, "centerOfMass=\"0 0.1 0\" ", "")?;
        x = swap(x, "width=\"1.5\" length=\"1.2\"", "width=\"4.5\" length=\"1.2\"")?;
    }
    std::fs::write(out.join(format!("{name}.xml")), x)?;

    let mut x = std::fs::read_to_string(Path::new(DATA).join("objects/bigBagPallet/lime/multiPurchaseBigBagPallet_lime.xml"))?;
    x = swap(x, LIME, &format!("{name}.xml"))?;
    x = swap(x, "<name>$l10n_fillType_lime</name>", &format!("<name>{title}</name>"))?;
    x = swap(x, "../../../../shared/xml/schema/vehicle.xsd", "https://validation.gdn.giants-software.com/xml/fs25/vehicle.xsd")?;
    if double {
        x = swap(x, "position=\"-1.55 ", "position=\"-3.2 ")?;
        x = swap(x, "width=\"3.1\"", "width=\"6.4\"")?;
    }
    std::fs::write(out.join(format!("buy_{name}.xml")), x)?;
    Ok(())
}

fn main() -> Result<()> {
    let root = Path::new("tests/T22_mod_dynamic");
    if root.exists() {
        return Err(format!("{} existiert bereits – nicht überschreiben", root.display()).into());
    }
    let (out, tmp) = (root.join(MOD), root.join("source"));
    std::fs::create_dir_all(&out)?;
    pallet(&out, &tmp, "singleBag", false)?;
    pallet(&out, &tmp, "doubleBag", true)?;

    cook("placeables/brandless/toolSheds/toolShed01/toolShed01.i3d", &tmp, &out.join("toolShed.i3d"), Ok, |_| Ok(()))?;
    let mut x = std::fs::read_to_string(Path::new(DATA).join("placeables/brandless/toolSheds/toolShed01/toolShed01.xml"))?;
    x = swap(x, "$l10n_shopItem_toolShedLarge", "$l10n_betterGE_shed")?;
    x = swap(x, "$data/placeables/brandless/toolSheds/toolShed01/toolShed01.i3d", "toolShed.i3d")?;
    x = swap(x, "../../../../../shared/xml/schema/placeable.xsd", "https://validation.gdn.giants-software.com/xml/fs25/placeable.xsd")?;
    std::fs::write(out.join("toolShed.xml"), x)?;
    std::fs::copy(Path::new(DATA).join("placeables/brandless/toolSheds/toolShed01/store_toolShed01.dds"), out.join("icon_dynamicTest.dds"))?;
    std::fs::write(out.join("modDesc.xml"), MOD_DESC)?;
    println!("{} geschrieben", out.display());
    Ok(())
}

const MOD_DESC: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="no" ?>
<modDesc descVersion="100" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="https://validation.gdn.giants-software.com/xml/fs25/modDesc.xsd">
    <author>Better GE</author>
    <version>1.0.0.0</version>
    <title>
        <en>Better GE dynamic collision test</en>
        <de>Better GE Test bewegliche Kollisionen</de>
    </title>
    <description>
        <en><![CDATA[Two pallets and a tool shed with collisions cooked by Better GE.]]></en>
        <de><![CDATA[Zwei Paletten und ein Geräteschuppen mit von Better GE gekochten Kollisionen.]]></de>
    </description>
    <iconFilename>icon_dynamicTest.png</iconFilename>
    <multiplayer supported="true"/>
    <storeItems>
        <storeItem xmlFilename="buy_singleBag.xml"/>
        <storeItem xmlFilename="buy_doubleBag.xml"/>
        <storeItem xmlFilename="singleBag.xml"/>
        <storeItem xmlFilename="doubleBag.xml"/>
        <storeItem xmlFilename="toolShed.xml"/>
    </storeItems>
    <l10n>
        <text name="betterGE_single">
            <en>Better GE 1: single bag</en>
            <de>Better GE 1: einzelner Sack</de>
        </text>
        <text name="betterGE_double">
            <en>Better GE 2: double bag</en>
            <de>Better GE 2: Doppelsack</de>
        </text>
        <text name="betterGE_shed">
            <en>Better GE 3: tool shed</en>
            <de>Better GE 3: Geräteschuppen</de>
        </text>
    </l10n>
</modDesc>
"#;
