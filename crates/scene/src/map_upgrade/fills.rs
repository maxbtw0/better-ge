//! Textures of filling types.
//!
//! FS25 draws tipped goods with four textures (`diffuse`, `normal`, `height`, `displacement`), FS22 had no relief.
//! Without all four the goods stay invisible on the ground. Relief and settings come from the most similar good of
//! the base game, the pictures of the map stay.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};
use rayon::prelude::*;

use super::look::{self, Look};
use super::terrain_node::slashes;
use super::{number, Output, Result, Source};

/// Goods of the base game that can lie on the ground.
struct Template {
    name: String,
    node: NodeId,
    textures: NodeId,
    angle: f32,
    look: Option<Look>,
}

/// Words in the name of a good and the good of the base game that behaves alike.
const ALIKE: [(&str, &str); 7] = [
    ("STRAW", "STRAW"),
    ("FERMENTED", "SILAGE"),
    ("SILAGE", "SILAGE"),
    ("SILO", "CHAFF"),
    ("DRY", "DRYGRASS_WINDROW"),
    ("HAY", "DRYGRASS_WINDROW"),
    ("WINDROW", "GRASS_WINDROW"),
];

fn angle(doc: &Document, fill: NodeId) -> f32 {
    doc.find(fill, "physics").and_then(|n| number(doc, n, "maxPhysicalSurfaceAngle")).unwrap_or(30.0)
}

fn name(doc: &Document, fill: NodeId) -> String {
    doc.get(fill, "name").unwrap_or_default().to_ascii_uppercase()
}

fn stem(file: &str) -> String {
    let file = file.to_ascii_lowercase();
    file.rsplit_once('.').map_or(file.clone(), |(s, _)| s.to_owned())
}

fn choose<'a>(list: &'a [Template], name: &str, diffuse: Option<&str>, angle: f32, look: impl FnOnce() -> Option<Look>, base: &Document) -> Option<&'a Template> {
    // Many mods borrow the picture of a good that FS25 has as well.
    if let Some(file) = diffuse.map(stem) {
        if let Some(t) = list.iter().find(|t| base.get(t.textures, "diffuse").is_some_and(|d| stem(&d) == file)) {
            return Some(t);
        }
    }
    if let Some((_, alike)) = ALIKE.iter().find(|(word, _)| name.contains(word) && !name.contains("BERRY")) {
        if let Some(t) = list.iter().find(|t| t.name == *alike) {
            return Some(t);
        }
    }
    let look = look();
    // Grain flows, grass piles up: that matters more than the color.
    let score = |t: &Template| (t.angle - angle).abs() * 2.0 + look.zip(t.look).map_or(0.0, |(a, b)| a.distance(&b));
    list.iter().min_by(|a, b| score(a).total_cmp(&score(b)))
}

/// Completes the filling types of a map. `tippable` are the goods of the base game with a height type.
pub(super) fn textures(source: &Source, doc: &mut Document, base: &Document, tippable: &BTreeSet<String>, out: &mut Output) -> Result<()> {
    let file = |name: &str| source.resolve(&source.root, name);
    let templates = base
        .iter_tag("fillType")
        .filter(|&n| tippable.contains(&name(base, n)))
        .filter_map(|n| {
            let textures = base.find(n, "textures")?;
            let complete = ["diffuse", "normal", "height", "displacement"].iter().all(|a| base.get_raw(textures, a).is_some());
            let look = Look::load(&file(&base.get(textures, "diffuse")?));
            complete.then(|| Template { name: name(base, n), node: n, textures, angle: angle(base, n), look })
        })
        .collect::<Vec<_>>();
    // Picture, picture with the wanted layout, specular map → places that use it.
    let mut jobs = BTreeMap::<(PathBuf, PathBuf, Option<PathBuf>), Vec<(NodeId, &str)>>::new();
    let mut log = Vec::new();
    for fill in doc.iter_tag("fillType").collect::<Vec<_>>() {
        let Some(node) = doc.find(fill, "textures") else { continue };
        let own = name(doc, fill);
        let diffuse = doc.get(node, "diffuse").map(|v| v.into_owned());
        let look = || Look::load(&file(diffuse.as_deref()?));
        let Some(t) = choose(&templates, &own, diffuse.as_deref(), angle(doc, fill), look, base) else { continue };
        let specular = doc.get(node, "specular").map(|v| file(&v)).filter(|f| assets::resolve_texture_path(f).is_some());
        doc.remove_attr(node, "specular");
        for (attr, value) in base.attrs(t.textures) {
            let present = doc.get(node, attr).is_some_and(|v| {
                // Pictures that only the old configuration mentions
                !matches!(attr, "diffuse" | "normal" | "distance") || assets::resolve_texture_path(&file(&v)).is_some()
            });
            if !present {
                doc.set(node, attr, value);
            }
        }
        for attr in ["diffuse", "normal", "distance"] {
            let (Some(have), Some(want)) = (doc.get(node, attr), base.get(t.textures, attr)) else { continue };
            // Textures of FS25 are complete, those of FS22 keep their gloss in the specular map.
            let path = file(&have);
            if path.starts_with(&source.paths.data_dir) {
                continue;
            }
            let gloss = specular.clone().filter(|_| attr == "normal");
            jobs.entry((path, file(&want), gloss)).or_default().push((node, attr));
        }
        for flag in ["isBulkType", "isBaleType", "isPalletType"] {
            if let (None, Some(v)) = (doc.get_raw(fill, flag), base.get(t.node, flag)) {
                doc.set(fill, flag, &v);
            }
        }
        if let Some(effects) = base.find(t.node, "effects") {
            match doc.find(fill, "effects") {
                None => {
                    let copy = doc.copy_subtree(base, effects)?;
                    doc.append_child(fill, copy)?;
                }
                Some(old) => {
                    if let (None, Some(clip)) = (doc.find(old, "alphaClip"), base.find(effects, "alphaClip")) {
                        let copy = doc.copy_subtree(base, clip)?;
                        doc.append_child(old, copy)?;
                    }
                }
            }
        }
        log.push(format!("{own} ({})", t.name));
    }
    let done = jobs
        .into_par_iter()
        .map(|((path, reference, gloss), places)| Ok((look::matching(&path, &reference, gloss.as_deref())?, path, places)))
        .collect::<Result<Vec<_>>>()?;
    let mut written = BTreeMap::<PathBuf, Vec<u8>>::new();
    for (bytes, path, places) in done {
        let Some(bytes) = bytes else { continue };
        // The original stays: models read other things from the same channels.
        let rel = path.strip_prefix(&source.root).or_else(|_| path.strip_prefix(&source.old)).unwrap_or(&path);
        let plain = slashes(&rel.with_extension("")).replace(['/', ':'], "_");
        let new = (1..)
            .map(|i| Path::new("fs22/fillPlanes").join(if i == 1 { format!("{plain}.dds") } else { format!("{plain}_{i}.dds") }))
            .find(|f| written.get(f).is_none_or(|b| *b == bytes))
            .expect("endless");
        for (node, attr) in places {
            doc.set(node, attr, &slashes(&new));
        }
        written.insert(new, bytes);
    }
    out.files.extend(written);
    if !log.is_empty() {
        out.log.push(t!("Textures of filling types completed with relief and settings of FS25 – {}", log.join(", ")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathConfig;

    #[test]
    fn tipped_goods_get_all_four_textures() {
        use assets::encode::{dds, DdsFormat};
        let dir = std::env::temp_dir().join(format!("better_ge_fills_{}", std::process::id()));
        let write = |name: &str, size: u32, color: [u8; 4], format| {
            let file = dir.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, dds(size, size, &color.repeat((size * size) as usize), format)).unwrap();
        };
        let mut goods = String::new();
        for (name, slope, color) in [("BARLEY", 15, [140, 129, 101, 255]), ("CANOLA", 15, [40, 35, 30, 255]), ("GRASS_WINDROW", 50, [78, 82, 44, 255])] {
            for kind in ["diffuse", "distance"] {
                write(&format!("new/f/{name}_{kind}.dds"), 16, color, DdsFormat::Bc7);
            }
            write(&format!("new/f/{name}_normal.dds"), 16, [128, 128, 60, 255], DdsFormat::Bc1);
            let files = ["diffuse", "normal", "height", "displacement", "distance"].map(|k| format!(r#"{k}="$data/f/{name}_{k}.png""#)).join(" ");
            goods += &format!(r#"<fillType name="{name}" isBulkType="true"><physics maxPhysicalSurfaceAngle="{slope}"/><effects><alphaClip value="0.2"/></effects><textures {files} unitSize="0.5"/></fillType>"#);
        }
        write("mod/seed_diffuse.dds", 8, [137, 125, 100, 255], DdsFormat::Bc7);
        write("mod/seed_normal.dds", 8, [128, 128, 250, 255], DdsFormat::Bc1);
        write("mod/seed_specular.dds", 8, [24, 200, 0, 255], DdsFormat::Bc1);
        let base = Document::parse(&format!("<map><fillTypes>{goods}</fillTypes></map>")).unwrap();
        let mut doc = Document::parse(
            r#"<map><fillTypes>
<fillType name="linseed"><physics maxPhysicalSurfaceAngle="15"/><textures diffuse="seed_diffuse.png" normal="seed_normal.png" specular="seed_specular.png" distance="gone.png"/></fillType>
<fillType name="RYE"><physics maxPhysicalSurfaceAngle="15"/><textures diffuse="$data/f/BARLEY_diffuse.png" normal="$data/f/BARLEY_normal.png" specular="$data/f/BARLEY_specular.png"/></fillType>
<fillType name="CLOVER_WINDROW"><physics maxPhysicalSurfaceAngle="50"/><effects prioritizedEffectType="ParticleEffect"/><textures diffuse="seed_diffuse.png" normal="seed_normal.png"/></fillType>
<fillType name="CLOVER"><physics maxPhysicalSurfaceAngle="50"/></fillType>
<fillType name="SEEDSTRAW"><physics maxPhysicalSurfaceAngle="50"/><textures diffuse="seed_diffuse.png" normal="seed_normal.png"/></fillType></fillTypes></map>"#,
        )
        .unwrap();
        let source = Source { root: dir.join("mod"), scene: "map.i3d".into(), configs: vec![], paths: PathConfig::with_data_dir(dir.join("new")), old: dir.join("old") };
        let tippable = ["BARLEY", "CANOLA", "GRASS_WINDROW"].map(String::from).into();
        let mut out = Output::default();
        textures(&source, &mut doc, &base, &tippable, &mut out).unwrap();
        let get = |i: usize, attr: &str| doc.get(doc.iter_tag("textures").nth(i).unwrap(), attr).map(|v| v.into_owned()).unwrap_or_default();
        assert_eq!([get(0, "height"), get(1, "height"), get(2, "height")], ["BARLEY", "BARLEY", "GRASS_WINDROW"].map(|n| format!("$data/f/{n}_height.png")));
        assert_eq!(get(0, "displacement"), "$data/f/BARLEY_displacement.png");
        // Missing picture, own picture in the new size, picture of FS25.
        assert_eq!(get(0, "distance"), "$data/f/BARLEY_distance.png");
        assert_eq!(get(0, "diffuse"), "fs22/fillPlanes/seed_diffuse.dds");
        assert_eq!(get(1, "normal"), "$data/f/BARLEY_normal.png");
        // The same normal map with and without a specular map are two files.
        assert_ne!(get(0, "normal"), get(2, "normal"));
        // Different relief, same picture: one file.
        assert_eq!(get(0, "diffuse"), get(2, "diffuse"));
        assert_eq!(out.files.len(), 3);
        let text = doc.write();
        assert!(!text.contains("specular"), "{text}");
        assert_eq!(text.matches("isBulkType").count(), 4);
        assert_eq!(text.matches("alphaClip").count(), 4, "{text}");
        assert_eq!(assets::dds::parse_header(&out.files[Path::new("fs22/fillPlanes/seed_diffuse.dds")]).unwrap().width, 16);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
