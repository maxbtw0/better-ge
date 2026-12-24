//! Erzeugt tests/T24_animation: ein Clip mit wenigen, weit entfernten Keys. Klärt im GE, ob zwischen Keys geglättet wird
//! und auf welchem Weg eine Drehung läuft (docs/ge-tests.md, T24).
//! Aufruf (Repo-Root): cargo run -p scene --example make_t24
use scene::animation::anim::{mask, Animation, AnimationSet, Clip, Key, Pose, Track};
use scene::glam::Vec3;
use scene::insert::Primitive;
use scene::{Command, InsertKind, MapDocument, NodeId, PathConfig, Transform};

const XML: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<i3D name=\"T24_animation\" version=\"1.6\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://i3d.giants.ch/schema/i3d-1.6.xsd\">\n  <Asset>\n    <Export program=\"GIANTS Editor 64bit\" version=\"10.0.14\"/>\n  </Asset>\n  <Files>\n  </Files>\n  <Materials>\n  </Materials>\n  <Shapes>\n  </Shapes>\n  <Scene>\n  </Scene>\n</i3D>\n";

type Error = Box<dyn std::error::Error>;

fn cube(map: &mut MapDocument, name: &str, at: Vec3, scale: Vec3) -> Result<NodeId, Error> {
    let n = map.insert_object(InsertKind::Primitive(Primitive::Cube))?;
    map.execute(Command::Rename { node: n, name: name.into() })?;
    map.execute(Command::SetTransform { node: n, transform: Transform { translation: at, scale, ..Transform::IDENTITY } })?;
    Ok(n)
}

fn main() -> Result<(), Error> {
    let doc = i3dxml::Document::from_bytes(XML.as_bytes())?;
    let mut map = MapDocument::from_document(doc, None, PathConfig::default());
    let mut nodes = Vec::new();
    let both_t = mask::TRANSLATION << mask::LINEAR_IN | mask::TRANSLATION << mask::LINEAR_OUT;
    let both_r = mask::ROTATION << mask::LINEAR_IN | mask::ROTATION << mask::LINEAR_OUT;

    // Hoch in 1 s, 2 s halten, wieder herunter. Neben jedem Würfel liegt eine Platte auf der Höhe des Haltens.
    for (name, x, linear) in [("1_heben_ohne_bits", 0.0, 0), ("2_heben_linear", 6.0, both_t)] {
        let n = cube(&mut map, name, Vec3::new(x, 0.0, 0.0), Vec3::ONE)?;
        cube(&mut map, "platte", Vec3::new(x + 2.0, 8.0, 0.0), Vec3::new(1.0, 0.05, 1.0))?;
        let key = |(time, y)| Key { time, pose: Pose { translation: Some([x, y, 0.0]), ..Default::default() }, linear };
        nodes.push((n, [(0.0, 0.0), (1000.0, 8.0), (3000.0, 8.0), (4000.0, 0.0)].map(key).to_vec()));
    }
    // Balken drehen sich um Y
    let turns: [(&str, f32, u32, &[(f32, f32)]); 4] = [
        ("3_drehen_-170_170", 14.0, 0, &[(0.0, -170.0), (4000.0, 170.0)]),
        ("4_drehen_-170_170_linear", 20.0, both_r, &[(0.0, -170.0), (4000.0, 170.0)]),
        ("5_drehen_0_360", 26.0, 0, &[(0.0, 0.0), (4000.0, 360.0)]),
        ("6_drehen_0_90_90_0", 32.0, 0, &[(0.0, 0.0), (1000.0, 90.0), (3000.0, 90.0), (4000.0, 0.0)]),
    ];
    for (name, x, linear, keys) in turns {
        let n = cube(&mut map, name, Vec3::new(x, 0.0, 0.0), Vec3::new(4.0, 0.3, 0.6))?;
        let key = |&(time, y): &(f32, f32)| Key { time, pose: Pose { rotation: Some([0.0, y.to_radians(), 0.0]), ..Default::default() }, linear };
        nodes.push((n, keys.iter().map(key).collect()));
    }
    let tracks = nodes.into_iter().map(|(n, keys)| Ok(Track { node_id: map.node_id_attr(n).ok_or("nodeId")?, keys })).collect::<Result<Vec<_>, Error>>()?;
    let clip = Clip { name: "test".into(), duration: 4000.0, tracks };
    map.edit_animation("Clip", |a| {
        *a = Animation { sets: vec![AnimationSet { name: "T24".into(), clips: vec![clip] }], ..Default::default() };
        Ok(())
    })?;
    let out = std::path::Path::new("tests/T24_animation");
    std::fs::create_dir_all(out)?;
    println!("{:?}", map.save(out.join("T24_animation.i3d"))?);
    Ok(())
}
