//! Erzeugt tests/T5_rotation_visibility: prüft Euler-Rotationsreihenfolge und vererbte Sichtbarkeit im GE.
//! Aufruf (Repo-Root): cargo run -p scene --example make_t5
use scene::glam::Vec3;
use scene::{Command, MapDocument};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut map = MapDocument::open("mapUS.i3d")?;
    let silo = map.find_by_name("sunflowerPaintedSiloLOD0").ok_or("silo not found")?;
    let pos = map.world_matrix(silo).ok_or("no matrix")?.w_axis.truncate();
    println!("Silo-Weltposition: {pos:?}");

    let group = |name: &str, t: Vec3, r: Vec3, visible: bool| {
        let mut attrs = vec![
            ("name".to_string(), name.to_string()),
            ("translation".to_string(), format!("{} {} {}", t.x, t.y, t.z)),
            ("rotation".to_string(), format!("{} {} {}", r.x, r.y, r.z)),
        ];
        if !visible {
            attrs.push(("visibility".to_string(), "false".to_string()));
        }
        Command::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs }
    };
    let silo_shape = |name: &str, parent| Command::CreateNode {
        parent: Some(parent),
        index: None,
        tag: "Shape".into(),
        attrs: vec![
            ("name".into(), name.into()),
            ("shapeId".into(), "2781".into()),
            ("castsShadows".into(), "true".into()),
            ("receiveShadows".into(), "true".into()),
            ("materialIds".into(), "548".into()),
        ],
    };

    // (a) Rotation "90 90 0": Hypothese R = Rz·Ry·Rx -> Silo-Achse (lokal +Y) zeigt nach Welt +X.
    //     Bei R = Rx·Ry·Rz zeigt sie nach Welt +Z.
    let rot = map.execute(group("T5_rot_90_90_0", pos + Vec3::new(0.0, 5.0, 45.0), Vec3::new(90.0, 90.0, 0.0), true))?.created.ok_or("create")?;
    map.execute(silo_shape("T5_rotSilo", rot))?;
    // (b) Unsichtbarer Eltern-Node mit sichtbarem Kind.
    let hid = map.execute(group("T5_hiddenParent", pos + Vec3::new(0.0, 0.0, -45.0), Vec3::ZERO, false))?.created.ok_or("create")?;
    map.execute(silo_shape("T5_visibleChildOfHidden", hid))?;

    let rot_world = map.world_matrix(rot).unwrap();
    println!("Unsere Vorhersage: Silo-Achse in Welt = {:?}", rot_world.transform_vector3(Vec3::Y));

    let out = std::path::Path::new("tests/T5_rotation_visibility");
    std::fs::create_dir_all(out)?;
    let report = map.save(out.join("mapUS.i3d"))?;
    println!("{report:?}");
    Ok(())
}
