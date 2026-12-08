//! Erzeugt tests/T6_clipDistance: gilt clipDistance einer TransformGroup für ihren Teilbaum?
//! Aufruf (Repo-Root): cargo run -p scene --example make_t6
use scene::glam::Vec3;
use scene::{Command, MapDocument, NodeId};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut map = MapDocument::open("mapUS.i3d")?;
    let silo = map.find_by_name("sunflowerPaintedSiloLOD0").ok_or("silo not found")?;
    let pos = map.world_matrix(silo).ok_or("no matrix")?.w_axis.truncate();

    let group = |map: &mut MapDocument, name: &str, t: Vec3, clip: Option<&str>| -> Result<NodeId, Box<dyn std::error::Error>> {
        let mut attrs = vec![
            ("name".to_string(), name.to_string()),
            ("translation".to_string(), format!("{} {} {}", t.x, t.y, t.z)),
        ];
        if let Some(c) = clip {
            attrs.push(("clipDistance".to_string(), c.to_string()));
        }
        let cmd = Command::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs };
        Ok(map.execute(cmd)?.created.ok_or("create")?)
    };
    let shape = |map: &mut MapDocument, name: &str, parent: NodeId, x: f32, clip: Option<&str>| -> Result<(), Box<dyn std::error::Error>> {
        let mut attrs: Vec<(String, String)> = vec![
            ("name".into(), name.into()),
            ("translation".into(), format!("{x} 0 0")),
            ("shapeId".into(), "2781".into()),
            ("materialIds".into(), "548".into()),
        ];
        if let Some(c) = clip {
            attrs.push(("clipDistance".into(), c.into()));
        }
        map.execute(Command::CreateNode { parent: Some(parent), index: None, tag: "Shape".into(), attrs })?;
        Ok(())
    };

    // 60 m östlich des Silos: Gruppe mit clipDistance 50, Kind A ohne eigenen Wert, Kind B mit 500.
    let g = group(&mut map, "T6_clipParent50", pos + Vec3::new(60.0, 0.0, 0.0), Some("50"))?;
    shape(&mut map, "T6_A_noOwnClip", g, 0.0, None)?;
    shape(&mut map, "T6_B_ownClip500", g, 15.0, Some("500"))?;
    // 60 m westlich: Gruppe ohne clipDistance, Kind C mit eigenem 50 (Referenz: verschwindet sicher bei ~50 m).
    let r = group(&mut map, "T6_reference", pos + Vec3::new(-60.0, 0.0, 0.0), None)?;
    shape(&mut map, "T6_C_ownClip50", r, 0.0, Some("50"))?;

    let out = std::path::Path::new("tests/T6_clipDistance");
    std::fs::create_dir_all(out)?;
    println!("{:?}", map.save(out.join("mapUS.i3d"))?);
    Ok(())
}
