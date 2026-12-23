//! Erzeugt tests/T21_convex_cooking: dynamische Körper **ohne** vorgekochte Kollision, damit der GE sie selbst kocht.
//! Im GE öffnen, „Speichern unter“ `ge.i3d` im selben Ordner; Vergleich mit unserem Ergebnis:
//! `cargo run --release -p collision --example dump_cm -- pack t21.bin tests/T21_convex_cooking`, danach `check t21.bin`.
//! `cooked.i3d` enthält dieselben Körper mit von Better GE gekochten Daten (übernimmt der GE sie unverändert?).
//! Aufruf (Repo-Root): cargo run --release -p scene --example make_t21 -- [punktlisten.txt]
//! oder nur eigene Körper: … -- --only tests/<Ordner> punktlisten.txt
//! Zusätzliche Körper: je Zeile `name;x y z;x y z;…`.
use shapes::{Entity, Indices, Mesh, MeshKind, MeshTrailer, ShapesFile, Subset};
use std::fmt::Write;

type V3 = [f32; 3];

fn mesh(id: u32, name: &str, positions: Vec<V3>) -> Entity {
    // Dreiecke der Hülle, damit der GE ein geschlossenes Mesh sieht; alle Punkte bleiben in der Vertexliste.
    let h = collision::hull::compute(&positions, 0.0, 0.0);
    let mut idx: Vec<u32> = Vec::new();
    for &f in &h.faces {
        let f = f as usize;
        let (mut poly, mut e) = (Vec::new(), f);
        loop {
            poly.push(h.original_vertex_index[h.edge_source(e)] as u32);
            e = h.next_edge_of_face(e);
            if e == f {
                break;
            }
        }
        for k in 1..poly.len() - 1 {
            idx.extend([poly[0], poly[k], poly[k + 1]]);
        }
    }
    let r = positions.iter().map(|p| p.iter().map(|v| v * v).sum::<f32>().sqrt()).fold(0.0, f32::max);
    let mut m = Mesh {
        kind: MeshKind::Shape,
        name: name.into(),
        id,
        bounding_sphere: Some([0.0, 0.0, 0.0, r]),
        options: 0,
        vtx_compression: Some(0.0),
        subsets: vec![Subset { first_vertex: 0, num_vertices: positions.len() as u32, first_index: 0, num_indices: idx.len() as u32, uv_densities: vec![] }],
        material_slots: Some(vec![String::new()]),
        indices: Indices::for_vertex_count(idx, positions.len()).unwrap(),
        normals: Some(positions.iter().map(|_| [0.0, 1.0, 0.0]).collect()),
        positions,
        tangents: None,
        uvs: [None, None, None, None],
        colors: None,
        skin: None,
        generic: None,
        trailer: MeshTrailer::Attachments(vec![]),
        tail: vec![],
    };
    m.sync_options();
    Entity::Mesh(m)
}

/// Profil (x, y) entlang z extrudiert.
fn prism(profile: &[[f32; 2]], z: f32) -> Vec<V3> {
    [-z, z].iter().flat_map(|&z| profile.iter().map(move |p| [p[0], p[1], z])).collect()
}
fn rotate(p: &[V3]) -> Vec<V3> {
    let (a, b, c) = (0.37f64.sin_cos(), 0.81f64.sin_cos(), 1.13f64.sin_cos());
    p.iter()
        .map(|q| {
            let [x, y, z] = q.map(f64::from);
            let (x, y) = (x * a.1 - y * a.0, x * a.0 + y * a.1);
            let (y, z) = (y * b.1 - z * b.0, y * b.0 + z * b.1);
            let (x, z) = (x * c.1 - z * c.0, x * c.0 + z * c.1);
            [x as f32, y as f32, z as f32]
        })
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Nur Punktlisten: eigener Ordner ohne die Standard-Messreihen
    let only = args.first().is_some_and(|a| a == "--only");
    let out = std::path::Path::new(if only { args[1].as_str() } else { "tests/T21_convex_cooking" });
    if out.exists() {
        return Err(format!("{} existiert bereits – nicht überschreiben", out.display()).into());
    }
    let mut bodies: Vec<(String, Vec<V3>)> = Vec::new();
    let deltas: Vec<f32> = std::iter::once(0.0)
        .chain((0..22).map(|k| 1e-6 * 10f32.powf(k as f32 * 0.22)))
        .collect();
    for (i, &d) in deltas.iter().enumerate().filter(|_| !only) {
        for t in [0.0f32, 0.55, 0.85] {
            // Punkt auf der rechten Kante, um d nach außen
            let p = prism(&[[-1.0, -1.0], [1.0, -1.0], [1.0 + d, t], [1.0, 1.0], [-1.0, 1.0]], 0.5);
            bodies.push((format!("edge_t{t}_d{i:02}"), p.clone()));
            bodies.push((format!("edgeR_t{t}_d{i:02}"), rotate(&p)));
        }
        let cube = prism(&[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]], 0.5);
        // nur eine Kante bekommt einen Punkt / flache Pyramide auf einer Fläche
        let single: Vec<V3> = cube.iter().copied().chain([[1.0 + d, 0.3, 0.5 + d]]).collect();
        let pyramid: Vec<V3> = cube.iter().copied().chain([[1.0 + d, 0.3, 0.1]]).collect();
        bodies.push((format!("single_d{i:02}"), single.clone()));
        bodies.push((format!("singleR_d{i:02}"), rotate(&single)));
        bodies.push((format!("pyramid_d{i:02}"), pyramid.clone()));
        bodies.push((format!("pyramidR_d{i:02}"), rotate(&pyramid)));
    }
    for k in 0..if only { 0 } else { 16 } {
        // dünne Platten rund um die 0,0316-m-Schwelle (Abstand nach dem Verkleinern = 0,8 · Dicke)
        let h = 0.0125 + 0.001 * k as f32;
        bodies.push((format!("plate_{k:02}"), prism(&[[-1.0, -h], [1.0, -h], [1.0, h], [-1.0, h]], 0.5)));
        let c = 0.02 + 0.003 * k as f32;
        bodies.push((format!("chamfer_{k:02}"), prism(&[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0 - c], [1.0 - c, 1.0], [-1.0, 1.0]], 0.5)));
    }
    if let Some(f) = args.get(if only { 2 } else { 0 }) {
        for l in std::fs::read_to_string(f)?.lines() {
            let mut it = l.split(';');
            let name = it.next().unwrap().to_string();
            bodies.push((name, it.map(|p| { let v: Vec<f32> = p.split(' ').map(|x| x.parse().unwrap()).collect(); [v[0], v[1], v[2]] }).collect()));
        }
    }
    std::fs::create_dir_all(out)?;
    let mut scene = String::new();
    let mut file = ShapesFile { version: 10, seed: 1, entities: vec![] };
    for (i, (name, p)) in bodies.into_iter().enumerate() {
        let id = i as u32 + 1;
        let pos = (4 * (i % 40), 4 * (i / 40));
        writeln!(scene, r#"    <Shape name="{name}" translation="{} 0 {}" shapeId="{id}" dynamic="true" nodeId="{}" materialIds="1"/>"#, pos.0, pos.1, id + 10)?;
        file.entities.push(mesh(id, &name, p));
    }
    println!("{} Körper", file.entities.len());
    file.save(out.join("input.i3d.shapes"))?;
    std::fs::write(
        out.join("input.i3d"),
        format!(
            "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n\n<i3D name=\"input.i3d\" version=\"1.6\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://i3d.giants.ch/schema/i3d-1.6.xsd\">\n  <Asset>\n    <Export program=\"GIANTS Editor 64bit\" version=\"10.0.14\"/>\n  </Asset>\n\n  <Files>\n  </Files>\n\n  <Materials>\n    <Material name=\"m\" materialId=\"1\" diffuseColor=\"0.5 0.5 0.5 1\"/>\n  </Materials>\n\n  <Shapes externalShapesFile=\"input.i3d.shapes\">\n  </Shapes>\n\n  <Scene>\n{scene}  </Scene>\n\n</i3D>\n"
        ),
    )?;
    let report = scene::MapDocument::open(out.join("input.i3d"))?.save(out.join("cooked.i3d"))?;
    println!("cooked.i3d: {} cm", report.cooked.convex_hulls);
    Ok(())
}
