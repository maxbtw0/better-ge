//! Erzeugt tests/T27_ge_create/better_ge/: eine von Better GE gespeicherte Map mit Spline-Oberfläche (Raster 4 × 3),
//! PP-Höhenmanipulator (33 × 33) und einem Würfel, dessen Mesh in der `.i3d.shapes` liegt. `nav.lua` schreibt die
//! Vertices, die der GE sieht, ins Log; `verts.txt` enthält die eigenen.
//! Protokoll: docs/ge-tests.md (T27). Aufruf (Repo-Root): cargo run --release -p scene --example make_t27
use std::fmt::Write;
use std::path::Path;

use scene::glam::Vec3;
use scene::insert::{InsertKind, Primitive};
use scene::spline_surface::SplineSurface;
use scene::{Command, MapDocument, PathConfig, Transform};

const XML: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>

<i3D name="nav" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>

  <Files>
  </Files>

  <Materials>
  </Materials>

  <Shapes>
  </Shapes>

  <Dynamics>
  </Dynamics>

  <Scene>
  </Scene>

</i3D>
"#;

const LUA: &str = r#"local root = getRootNode()
for i = 0, getNumOfChildren(root) - 1 do
    local n = getChildAt(root, i)
    print("NODE " .. getName(n))
    if getName(n) == "splineSurface" then
        local _, v = getShapeVertexPositions(n)
        for _, p in ipairs(v) do
            if type(p) == "table" then
                local t = {}
                for _, c in pairs(p) do t[#t + 1] = string.format("%.6g", c) end
                print("VERT " .. table.concat(t, " "))
            else
                print("VERT " .. string.format("%.6g", p))
            end
        end
    end
end
print("NAVDONE")
"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = Path::new("tests/T27_ge_create/better_ge");
    std::fs::create_dir_all(out)?;
    let hill = |i: usize| {
        let d = Vec3::new((i % 33) as f32 - 16.0, 0.0, (i / 33) as f32 - 16.0).length();
        (12.0 * (1.0 - d / 16.0)).max(0.0) as u8
    };
    // 16 Bit Graustufen, 256 = 1 m
    let px: Vec<u8> = (0..33 * 33).flat_map(|i| [hill(i), 0]).collect();
    let mut png = png::Encoder::new(std::fs::File::create(out.join("hill.png"))?, 33, 33);
    png.set_color(png::ColorType::Grayscale);
    png.set_depth(png::BitDepth::Sixteen);
    png.write_header()?.write_image_data(&px)?;

    let path = out.join("nav.i3d");
    let mut map = MapDocument::from_document(i3dxml::Document::parse(XML)?, Some(path.clone()), PathConfig::default());
    let surface = map.insert_object(InsertKind::SplineSurface)?;
    let points = (0..12).map(|i| Vec3::new((i % 4) as f32 * 2.0, ((i * 7) % 5) as f32 * 0.8, (i / 4) as f32 * 3.0)).collect();
    map.set_spline_surface(surface, &SplineSurface { num_u: 4, num_v: 3, points, ..map.spline_surface(surface).ok_or("Oberfläche fehlt")?.clone() })?;
    let place = |map: &mut MapDocument, node, x: f32| {
        let transform = Transform { translation: Vec3::new(x, 0.0, 0.0), ..map.local_transform(node) };
        map.execute(Command::SetTransform { node, transform })
    };
    let manipulator = map.insert_height_manipulator(&std::path::absolute(out.join("hill.png"))?)?;
    place(&mut map, manipulator, 30.0)?;
    let cube = map.insert_object(InsertKind::Primitive(Primitive::Cube))?;
    place(&mut map, cube, -5.0)?;
    let mut text = String::new();
    for p in &map.mesh(surface).ok_or("Mesh fehlt")?.positions {
        writeln!(text, "{} {} {}", p[0], p[1], p[2])?;
    }
    std::fs::write(out.join("verts.txt"), text)?;
    std::fs::write(out.join("nav.lua"), LUA)?;
    map.save(&path)?;
    println!("{}", std::fs::read_to_string(&path)?);
    Ok(())
}
