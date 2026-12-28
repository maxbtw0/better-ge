//! Erzeugt tests/T30_traffic/FS25_betterGE_trafficTest: im Spiel startbare Map zum Prüfen des AI-Verkehrs aus dem Road Toolkit.
//! Verkehr fährt nur im Kreis: ein geschlossener Rundkurs, zwei Querstraßen, ein Kreisverkehr in der Mitte, überall
//! Abbiegestreifen. Keine Spur endet im Leeren. Die Verkehrs-Splines des Basegames sind entfernt.
//! Protokoll: docs/ge-tests.md (T30). Aufruf (Repo-Root): cargo run --release -p scene --example make_t30
//! Mit einem Vorlagenordner als Argument kommt derselbe Rundkurs in diese Map: tests/T31_trafficTemplate/FS25_betterGE_trafficTemplate.
use std::path::Path;

use scene::glam::{Vec2, Vec3};
use scene::roads::*;
use scene::{Command, MapDocument, Transform};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const GAME: &str = "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25";
const OUT: &str = "tests/T30_traffic/FS25_betterGE_trafficTest";
const OUT_TEMPLATE: &str = "tests/T31_trafficTemplate/FS25_betterGE_trafficTemplate";
/// Halbe Größe des Rundkurses (m).
const SIZE: Vec2 = Vec2::new(130.0, 95.0);

fn copy_dir(from: &Path, to: &Path, caches: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t, caches)?;
        } else if caches || !e.file_name().to_string_lossy().ends_with(".cache") {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

/// Achsen relativ zur Mitte: Rundkurs (endet am Anfang) und die beiden Querstraßen.
fn axes() -> [Vec<Vec2>; 3] {
    let ring = (0..=16).map(|k| {
        // Abgerundetes Rechteck
        let d = Vec2::from_angle((k % 16) as f32 / 16.0 * std::f32::consts::TAU);
        d * SIZE * (d.x.powi(4) + d.y.powi(4)).powf(-0.25)
    });
    let across = |a: Vec2| [-1.0, -0.6, 0.0, 0.6, 1.0].map(|k| a * k).to_vec();
    [ring.collect(), across(Vec2::new(SIZE.x, 0.0)), across(Vec2::new(0.0, SIZE.y))]
}

fn main() -> Result<()> {
    let template = std::env::args().nth(1);
    let out = Path::new(if template.is_some() { OUT_TEMPLATE } else { OUT });
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    // Die Caches der Vorlage bleiben: Ohne terrain.occluders.cache blieb T30 im Spiel beim Laden stehen
    copy_dir(Path::new(template.as_deref().unwrap_or("tests/T3_localTerrain_cultivatedSquare")), out, template.is_some())?;
    let i3d = out.join(if template.is_some() { "maps/mapEU.i3d" } else { "mapUS.i3d" });
    let mut map = MapDocument::open(&i3d)?;
    map.load_heightmap()?;

    // Platz mit wenig Gefälle, wenigen Objekten und ohne Felder unter den Straßen
    let corridor: Vec<Vec2> = axes().iter().flat_map(|a| a.windows(2).flat_map(|w| (0..12).map(|k| w[0].lerp(w[1], k as f32 / 12.0))).collect::<Vec<_>>()).collect();
    let objects: Vec<Vec2> = map.nodes().iter().filter(|&&n| map.shape_id(n).is_some() || map.attr(n, "referenceId").is_some()).filter_map(|&n| map.world_matrix(n)).map(|m| Vec2::new(m.w_axis.x, m.w_axis.z)).collect();
    let fields: Vec<Vec<Vec2>> = map.field_set().fields.iter().map(|f| f.points.iter().map(|p| Vec2::new(p.world.x, p.world.z)).collect()).collect();
    let mut best: Option<(f32, Vec2, String)> = None;
    for c in (-31..=31).flat_map(|x| (-31..=31).map(move |y| Vec2::new(x as f32, y as f32) * 25.0)) {
        let Some(h) = corridor.iter().map(|&p| map.terrain_height_at(p.x + c.x, p.y + c.y)).collect::<Option<Vec<f32>>>() else { continue };
        let (lo, hi) = h.iter().fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        let steep = h.windows(2).map(|w| (w[0] - w[1]).abs()).filter(|d| *d < 30.0).fold(0.0, f32::max);
        let near: Vec<Vec2> = objects.iter().map(|&p| p - c).filter(|p| p.x.abs() < SIZE.x + 20.0 && p.y.abs() < SIZE.y + 20.0).collect();
        let hits = near.iter().filter(|p| corridor.iter().any(|q| q.distance(**p) < 9.0)).count();
        let crops = corridor.iter().filter(|&&p| fields.iter().any(|f| f.len() > 2 && scene::fields::geom::contains(f, p + c))).count();
        // Wasser liegt in den Tälern
        let score = (hi - lo) + steep * 6.0 + hits as f32 * 0.4 + crops as f32 * 2.0 + if lo < 45.0 { 500.0 } else { 0.0 } + if template.is_some() { c.length() * 0.01 } else { 0.0 };
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((score, c, format!("Höhen {lo:.0}–{hi:.0} m, {hits} Objekte und {crops}/{} Punkte auf Feldern", corridor.len())));
        }
    }
    let (_, centre, about) = best.ok_or("kein Platz")?;
    println!("Mitte {centre}: {about}");

    // Nur unser Verkehr soll fahren. Die Gruppe mit den Stellplätzen bleibt: Das Spiel braucht sie als letztes Kind.
    if let Some(system) = map.traffic_system() {
        let old = map.children(system).into_iter().filter(|&n| map.name(n) != "parkedCars").collect();
        map.execute(Command::DeleteNodes { nodes: old })?;
    }

    let road = Road { speed: 50.0, ..Road::preset(RoadKind::Main, 2) };
    let old = Road { wear: Wear { patches: 0.5, ..Default::default() }, ..road.clone() };
    for (axis, r) in axes().iter().zip([&road, &old, &road]) {
        let points: Vec<Vec3> = axis.iter().map(|p| *p + centre).map(|p| Vec3::new(p.x, map.terrain_height_at(p.x, p.y).unwrap_or(0.0), p.y)).collect();
        map.create_road(&points, r)?;
    }
    let mut net = map.road_network();
    for j in map.road_junctions() {
        let mut s = j.settings.clone();
        if j.pos.distance(centre) < 10.0 {
            (s.kind, s.radius) = (JunctionKind::Roundabout, 12.0);
        } else {
            s.radius = 12.0;
            for a in &j.arms {
                s.set_arm(ArmSettings { left: true, right: true, length: 25.0, ..s.arm(a.road_id, a.out > 0.0) });
            }
        }
        net.set_junction(s);
    }
    map.set_road_network(&net)?;
    println!("{:?}", map.generate_roads(None, true)?);

    let system = map.traffic_system().ok_or("TrafficSystem fehlt")?;

    // Objekte auf der Fahrbahn versenken statt löschen: Indexpfade anderer Dateien bleiben gültig
    let roads = map.roads_root().ok_or("roads fehlt")?;
    let skip: std::collections::HashSet<_> = map.subtree(roads).into_iter().chain(map.subtree(system)).collect();
    let world: Vec<Vec2> = corridor.iter().map(|&p| p + centre).collect();
    let blocked: Vec<_> = map.nodes().iter().copied().filter(|n| !skip.contains(n) && (map.shape_id(*n).is_some() || map.attr(*n, "referenceId").is_some())).filter(|&n| {
        map.world_matrix(n).is_some_and(|m| world.iter().any(|q| q.distance(Vec2::new(m.w_axis.x, m.w_axis.z)) < 9.0))
    }).collect();
    println!("{} Objekte versenkt", blocked.len());
    for n in blocked {
        let t = map.local_transform(n);
        map.execute(Command::SetTransform { node: n, transform: Transform { translation: t.translation - Vec3::Y * 200.0, ..t } })?;
    }

    // Jede Spur muss in eine andere münden
    let lanes: Vec<(String, Vec3, Vec3)> = map.subtree(system).iter().filter_map(|n| {
        let s = map.spline(*n)?;
        Some((map.name(*n), Vec3::from(*s.points.first()?), Vec3::from(*s.points.last()?)))
    }).collect();
    let open: Vec<&str> = lanes.iter().filter(|a| !lanes.iter().any(|b| b.1 == a.2) || !lanes.iter().any(|b| b.2 == a.1)).map(|l| &l.0[..]).collect();
    println!("{} Verkehrs-Splines, offen: {open:?}", lanes.len());
    if !open.is_empty() {
        return Err("Verkehr läuft nicht im Kreis".into());
    }

    // Start neben der Straße zwischen Kreisel und Rundkurs, Blick zum Kreisel
    let start = map.find_by_name("careerStartPoint").ok_or("careerStartPoint fehlt")?;
    let p = centre + Vec2::new(34.0, 22.0);
    let translation = Vec3::new(p.x, map.terrain_height_at(p.x, p.y).unwrap_or(0.0) + 0.3, p.y);
    let yaw = (centre - p).x.atan2((centre - p).y);
    map.execute(Command::SetTransform { node: start, transform: Transform { translation, rotation_deg: Vec3::new(0.0, yaw.to_degrees(), 0.0), ..map.local_transform(start) } })?;
    println!("Start {translation}");
    map.save(&i3d)?;
    std::fs::write(out.join("loadLog.lua"), LOAD_LOG)?;
    if template.is_some() {
        return template_mod_desc(out);
    }
    drop_orphans(&i3d)?;

    let xml = std::fs::read_to_string(Path::new(GAME).join("data/maps/mapUS/mapUS.xml"))?;
    let from = "<filename>$data/maps/mapUS/mapUS.i3d</filename>";
    if !xml.contains(from) {
        return Err("mapUS.xml hat sich geändert".into());
    }
    std::fs::write(out.join("mapUS.xml"), xml.replace(from, "<filename>mapUS.i3d</filename>").replace("../../../shared/xml/schema/mission00.xsd", "https://validation.gdn.giants-software.com/xml/fs25/mission00.xsd"))?;
    for f in ["icon.dds", "preview.dds"] {
        std::fs::copy(Path::new(GAME).join("sdk/maps/mapUS").join(f), out.join(f))?;
    }
    std::fs::write(out.join("modDesc.xml"), MOD_DESC)?;
    println!("{OUT} geschrieben");
    Ok(())
}

/// Eigener Name neben der Vorlage im Mod-Ordner, dazu das Ladeprotokoll.
fn template_mod_desc(out: &Path) -> Result<()> {
    let path = out.join("modDesc.xml");
    let mut xml = std::fs::read_to_string(&path)?;
    for (from, to) in [
        ("DEIN NAME", "Better GE"),
        ("Template Map Multifruit</en>", "Better GE traffic test (template)</en>"),
        ("Template Map Multifrucht</de>", "Better GE Verkehrstest (Vorlage)</de>"),
        ("id=\"MultifruitModMap\"", "id=\"BetterGETrafficTemplate\""),
        ("    <maps>", "    <extraSourceFiles>\n        <sourceFile filename=\"loadLog.lua\"/>\n    </extraSourceFiles>\n    <maps>"),
    ] {
        if !xml.contains(from) {
            return Err(format!("modDesc.xml: {from} fehlt").into());
        }
        xml = xml.replace(from, to);
    }
    std::fs::write(path, xml)?;
    println!("{} geschrieben", out.display());
    Ok(())
}

/// UserAttributes gelöschter Nodes entfernen, damit nur der Verkehr von der Basegame-Map abweicht.
fn drop_orphans(path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(path)?;
    let id = |l: &str| l.split_once("nodeId=\"").and_then(|(_, r)| r.split_once('"')).map(|(n, _)| n.to_owned());
    let nodes: std::collections::HashSet<String> = text.lines().filter(|l| !l.trim_start().starts_with("<UserAttribute ")).filter_map(id).collect();
    let (mut kept, mut skip, mut dropped) = (String::with_capacity(text.len()), false, 0);
    for l in text.split_inclusive('\n') {
        if l.trim_start().starts_with("<UserAttribute ") && id(l).is_some_and(|n| !nodes.contains(&n)) {
            (skip, dropped) = (true, dropped + 1);
        }
        if !skip {
            kept.push_str(l);
        }
        if l.trim() == "</UserAttribute>" {
            skip = false;
        }
    }
    println!("{dropped} verwaiste UserAttributes entfernt");
    Ok(std::fs::write(path, kept)?)
}

/// Meldet jeden Ladeschritt im `log.txt`: Bleibt das Laden stehen, nennt die letzte Zeile die Stelle.
const LOAD_LOG: &str = r#"-- Better GE traffic test: writes every loading step to log.txt, so a hang names its place.
local function wrap(class, className, name)
    local original = class[name]
    if type(original) ~= "function" then
        return
    end
    class[name] = function(...)
        print("betterGE> " .. className .. "." .. name)
        return original(...)
    end
end

local steps = {
    TrafficSystem = {"onCreate", "new", "load", "delete"},
    PedestrianSystem = {"onCreate", "new", "load"},
    AISystem = {"onCreateAIRoadSpline", "loadMapData", "onTerrainLoaded", "loadCostMap"},
    FieldUtil = {"onCreate"},
    Ferry = {"onCreate"},
    ShipMover = {"onCreate"},
    ShipStatic = {"onCreate"},
    Placeable = {"onCreate"},
    Collectible = {"onCreate"},
    CollectibleTarget = {"onCreate"},
    NPCSpot = {"onCreate"},
    SimpleHusbandry = {"onCreate"},
    ShopTrigger = {"onCreate"},
    AnimalLoadingTrigger = {"onCreate"},
    DestructibleMapObjectSystem = {"onCreateGroup"},
    Environment = {"onCreateWater", "onCreateSunLight"},
    BaseMission = {"onCreateStoreSpawnPlace", "loadMapFinished"},
    FSBaseMission = {"loadMapFinished", "initTerrain", "onFinishedLoading"},
    Mission00 = {"onCreateStartPoint", "loadMission00Finished", "loadMapFinished", "loadAdditionalFilesFinished", "onStartMission"},
}
for className, names in pairs(steps) do
    local class = _G[className]
    if type(class) == "table" then
        for _, name in ipairs(names) do
            wrap(class, className, name)
        end
    else
        print("betterGE> no class " .. className)
    end
end
"#;

const MOD_DESC: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="no" ?>
<modDesc descVersion="100" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="https://validation.gdn.giants-software.com/xml/fs25/modDesc.xsd">
    <author>Better GE</author>
    <version>1.0.0.0</version>
    <title>
        <en>Better GE traffic test</en>
        <de>Better GE Verkehrstest</de>
    </title>
    <description>
        <en><![CDATA[Closed circuit with two cross roads and a roundabout to check AI traffic.]]></en>
        <de><![CDATA[Geschlossener Rundkurs mit zwei Querstraßen und Kreisverkehr zum Prüfen des AI-Verkehrs.]]></de>
    </description>
    <iconFilename>icon.png</iconFilename>
    <multiplayer supported="false"/>
    <extraSourceFiles>
        <sourceFile filename="loadLog.lua"/>
    </extraSourceFiles>
    <maps>
        <map id="BetterGETrafficTest" className="Mission00" filename="$dataS/scripts/mission00.lua" configFilename="mapUS.xml" defaultVehiclesXMLFilename="$data/maps/mapUS/config/vehicles.xml" defaultHandToolsXMLFilename="$dataS/maps/handTools.xml" defaultPlaceablesXMLFilename="$data/maps/mapUS/config/placeables.xml" defaultItemsXMLFilename="$data/maps/mapUS/config/items.xml">
            <title>
                <en>Better GE traffic test</en>
                <de>Better GE Verkehrstest</de>
            </title>
            <description>
                <en>Closed circuit with roundabout. You start next to the road.</en>
                <de>Rundkurs mit Kreisverkehr. Der Start liegt direkt an der Straße.</de>
            </description>
            <iconFilename>preview.png</iconFilename>
        </map>
    </maps>
</modDesc>
"#;
