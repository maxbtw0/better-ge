//! Erzeugt tests/T10_splines: Splines mit bekannten CVs. Im GE die angezeigten Abstände an den Edit Points
//! ablesen → entscheidet die Randbedingung der kubischen Splines (siehe docs/ge-tests.md, T10).
//! Aufruf (Repo-Root): cargo run -p scene --example make_t10
use scene::glam::Vec3;
use scene::spline::Curve;
use scene::{Command, InsertKind, MapDocument, PathConfig};
use shapes::{Entity, SplineKind};

const XML: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<i3D name=\"T10_splines\" version=\"1.6\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://i3d.giants.ch/schema/i3d-1.6.xsd\">\n  <Asset>\n    <Export program=\"GIANTS Editor 64bit\" version=\"10.0.14\"/>\n  </Asset>\n  <Files>\n  </Files>\n  <Materials>\n  </Materials>\n  <Shapes>\n  </Shapes>\n  <Scene>\n  </Scene>\n</i3D>\n";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let doc = i3dxml::Document::from_bytes(XML.as_bytes())?;
    let mut map = MapDocument::from_document(doc, None, PathConfig::default());
    let specs: [(&str, f32, SplineKind, bool, Vec<[f32; 3]>); 4] = [
        ("T10_open3", 0.0, SplineKind::Cubic, false, vec![[0.0, 0.0, 0.0], [20.0, 0.0, 80.0], [100.0, 0.0, 0.0]]),
        ("T10_open5", 150.0, SplineKind::Cubic, false, vec![[0.0, 0.0, 0.0], [10.0, 0.0, 30.0], [30.0, 5.0, -20.0], [50.0, 0.0, 40.0], [80.0, 0.0, 0.0]]),
        ("T10_closed4", 300.0, SplineKind::Cubic, true, vec![[0.0, 0.0, 0.0], [60.0, 0.0, 0.0], [60.0, 0.0, 40.0], [0.0, 0.0, 40.0]]),
        ("T10_linear3", 450.0, SplineKind::Linear, false, vec![[0.0, 0.0, 0.0], [30.0, 0.0, 40.0], [30.0, 0.0, 100.0]]),
    ];
    for (name, x, kind, closed, points) in specs {
        let n = map.insert_object(InsertKind::Spline)?;
        map.execute(Command::Rename { node: n, name: name.into() })?;
        map.execute(Command::SetAttribute { node: n, name: "translation".into(), value: Some(format!("{x} 0 0")) })?;
        let id: u32 = map.attr(n, "shapeId").ok_or("shapeId")?.parse()?;
        let shapes = map.shapes_mut().ok_or("shapes")?;
        let Some(Entity::Spline(s)) = shapes.entities.iter_mut().find(|e| e.id() == Some(id)) else { return Err("spline".into()) };
        s.kind = kind;
        s.flags1 = closed as u32;
        s.points = points;
        s.name = format!("{name}Shape");
        let s = map.spline(n).ok_or("spline")?;
        let c = Curve::of(s, |p: Vec3| p);
        let d: Vec<String> = c.ep_distances().iter().map(|v| format!("{v:.2}")).collect();
        println!("{name}: EP-Abstände {} · Länge {:.2}", d.join(" / "), c.length());
    }
    let out = std::path::Path::new("tests/T10_splines");
    std::fs::create_dir_all(out)?;
    println!("{:?}", map.save(out.join("T10_splines.i3d"))?);
    Ok(())
}
