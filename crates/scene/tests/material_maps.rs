//! Autocomplete: passende Normal und Gloss Map neben der Diffuse Map, sonst die Standardtexturen.

use scene::{MapDocument, OpenOptions, PathConfig};

const XML: &str = r#"<i3D name="t" version="1.6"><Files>
<File fileId="1" filename="tex/wood_diffuse.dds"/><File fileId="2" filename="tex/fehlt.dds"/><File fileId="3" filename="tex/stone.dds"/>
<File fileId="4" filename="tex/eigen_normal.dds"/><File fileId="5" filename="$data/x/brick_diffuse.png"/><File fileId="6" filename="tex/allein.png"/>
<File fileId="7" filename="$data/shaders/vehicleShader.xml"/><File fileId="8" filename="$data/shared/default_normal.png"/><File fileId="9" filename="tex/WOOD_normal.dds"/></Files>
<Materials><Material name="wood" materialId="1"><Texture fileId="1"/><Normalmap fileId="2"/></Material>
<Material name="stone" materialId="2"><Texture fileId="3"/><Normalmap fileId="4"/></Material>
<Material name="game" materialId="3"><Texture fileId="5"/><Normalmap fileId="8"/></Material>
<Material name="alone" materialId="4"><Texture fileId="6"/></Material>
<Material name="vehicle" materialId="5" customShaderId="7"><Texture fileId="1"/></Material>
<Material name="plain" materialId="6"/>
<Material name="case" materialId="7"><Texture fileId="1"/><Normalmap fileId="9"/></Material></Materials><Scene/></i3D>"#;

#[test]
fn maps_are_found_next_to_the_diffuse_or_fall_back() {
    let dir = std::env::temp_dir().join(format!("betterge-complete-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for f in ["tex/wood_diffuse.dds", "tex/Wood_Normal.dds", "tex/wood_specular.png", "tex/wood_vmask.dds", "tex/stone.dds", "tex/stone_normal.dds",
        "tex/eigen_normal.dds", "tex/allein.png", "data/x/brick_diffuse.dds", "data/x/brick_normal.dds", "data/x/brick_specular.dds"] {
        let f = dir.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "").unwrap();
    }
    std::fs::write(dir.join("t.i3d"), XML).unwrap();
    let opts = OpenOptions { paths: PathConfig::with_data_dir(dir.join("data")), load_shapes: false };
    let map = MapDocument::open_with(dir.join("t.i3d"), opts).unwrap();
    let get = |id| -> Vec<(&str, String, bool)> { map.complete_maps(id).unwrap().into_iter().map(|c| (c.slot, c.filename, c.fallback)).collect() };
    let hit = |slot, f: &str| (slot, f.to_string(), false);
    let default = |slot, f: &str| (slot, format!("$data/shared/{f}.png"), true);
    assert_eq!(get(1), [hit("Normalmap", "tex/Wood_Normal.dds"), hit("Glossmap", "tex/wood_specular.png")], "Schreibweise der Festplatte");
    assert_eq!(get(2), [default("Glossmap", "default_specular")], "eigene Normal Map bleibt");
    assert_eq!(get(3), [hit("Normalmap", "$data/x/brick_normal.png"), hit("Glossmap", "$data/x/brick_specular.png")], "Standardtextur wird ersetzt");
    assert_eq!(get(4), [default("Normalmap", "default_normal"), default("Glossmap", "default_specular")]);
    assert_eq!(get(5)[1], hit("Glossmap", "tex/wood_vmask.dds"));
    assert!(map.complete_maps(6).is_err() && map.complete_maps(99).is_err());
    assert_eq!(get(7)[0], hit("Normalmap", "tex/Wood_Normal.dds"), "falsche Schreibweise wird berichtigt");
    let _ = std::fs::remove_dir_all(dir);
}
