//! Vorschaubild einer Foliage (Fenster „Foliage Layers“): die Pflanze im Zustand `harvestReady`.
//!
//! Quelle ist das Billboard des Zustands (LOD mit Material-Variante `BILLBOARD*`, sonst die letzte LOD): genau der
//! UV-Bereich seines Meshes (bei Billboards eine der 8 Ansichten, z. B. `wheatStage04LOD1_diffuse` 4096×512),
//! freigestellt wie im Renderer – `alphaMap` (R) bzw. bei `SEASONAL` `mMaskMap` (R + G) mit Farbe aus dem
//! Sommer-Viertel des 2×2-Jahreszeiten-Atlas (siehe `docs/format/foliage.md`). Beschnitten auf die deckenden Pixel und
//! unten mittig in ein Quadrat eingepasst.
//! Ohne `harvestReady` (Deko-Pflanzen, Büsche, Steine): erster Zustand mit Shapes.

use std::path::Path;

use render::assets::foliage_xml::{parse_index_path, shape_source_path, FoliageState, FoliageXml};
use render::assets::{load_texture, resolve_texture_path, LoadOptions};
use scene::{MapDocument, NodeId, OpenOptions, PathConfig};

/// Fertiges Icon (RGBA, nicht vormultipliziert).
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub size: usize,
    pub rgba: Vec<u8>,
}

/// Zustand, den das Icon zeigt: `harvestReady` bzw. der erste mit `isHarvestReady="true"` (Mais: `harvestReady3`),
/// sonst der erste mit Shapes (außer `invisible`).
pub fn icon_state(states: &[FoliageState]) -> Option<&FoliageState> {
    states
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case("harvestReady") && !s.shapes.is_empty())
        .or_else(|| states.iter().find(|s| s.harvest_ready && !s.shapes.is_empty()))
        .or_else(|| states.iter().find(|s| !s.shapes.is_empty() && !s.name.eq_ignore_ascii_case("invisible")))
}

/// Node zu einem Indexpfad (erste Zahl = Wurzelknoten, dann Kindindizes).
fn node_at(doc: &MapDocument, path: &[u32]) -> Option<NodeId> {
    let mut n = *doc.roots().get(*path.first()? as usize)?;
    for &i in &path[1..] {
        n = *doc.children(n).get(i as usize)?;
    }
    Some(n)
}

/// RGBA-Bild einer Textur (oberste Stufe ≤ `max_size`).
fn load_rgba(path: &Path, max_size: u32) -> Result<(usize, usize, Vec<u8>), String> {
    let r = resolve_texture_path(path).ok_or_else(|| format!("{} fehlt", path.display()))?;
    let t = load_texture(&r, &LoadOptions { max_size }).map_err(|e| e.to_string())?;
    let (w, h) = t.mip_size(0);
    Ok((w as usize, h as usize, t.decode_level(0).map_err(|e| e.to_string())?))
}

/// Geladene Textur (RGBA8).
struct Img {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Img {
    fn load(path: &Path, max_size: u32) -> Result<Img, String> {
        let (w, h, px) = load_rgba(path, max_size)?;
        Ok(Img { w, h, px })
    }

    /// Nächster Texel an Textur-UV (0,0 = oben links), wiederholt wie beim Rendern.
    fn at(&self, u: f32, v: f32) -> [u8; 4] {
        let x = ((u.rem_euclid(1.0) * self.w as f32) as usize).min(self.w - 1);
        let y = ((v.rem_euclid(1.0) * self.h as f32) as usize).min(self.h - 1);
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }
}

/// Icon der Foliage-XML `xml` mit Kantenlänge `size`.
pub fn plant_icon(xml: &Path, paths: &PathConfig, size: usize) -> Result<Icon, String> {
    let x = FoliageXml::load(xml).map_err(|e| format!("{}: {e}", xml.display()))?;
    let layer = x.layers.first().ok_or("keine foliageLayer")?;
    let state = icon_state(&layer.states).ok_or("kein Zustand mit Shapes")?;
    let shape = state.shapes.iter().max_by(|a, b| a.probability.total_cmp(&b.probability)).ok_or("keine foliageShape")?;
    let src = shape_source_path(xml, layer);
    let doc = MapDocument::open_with(&src, OpenOptions { paths: paths.clone(), load_shapes: true }).map_err(|e| format!("{}: {e}", src.display()))?;
    // (Material, UV-Bereich in Texturkoordinaten) je LOD, letzte zuerst; Billboard bevorzugt
    let lods: Vec<(&scene::Material, [f32; 4])> = shape
        .lods
        .iter()
        .rev()
        .filter_map(|l| {
            let n = node_at(&doc, &parse_index_path(&l.block_shape)?)?;
            let id: u32 = doc.attr(n, "materialIds")?.split(|c: char| c == ',' || c.is_whitespace()).next()?.trim().parse().ok()?;
            let shape_id: u32 = doc.attr(n, "shapeId")?.trim().parse().ok()?;
            let rect = match doc.shape_entity(shape_id) {
                Some(shapes::Entity::Mesh(m)) => m.uvs[0].as_ref().filter(|uv| !uv.is_empty()).map(|uv| {
                    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                    for p in uv {
                        let (u, v) = (p[0], 1.0 - p[1]);
                        r = [r[0].min(u), r[1].min(v), r[2].max(u), r[3].max(v)];
                    }
                    // UVs dürfen außerhalb 0…1 liegen (Textur wiederholt, z. B. Rüben u 1…2): Bereich höchstens 1 breit
                    [r[0], r[1], r[2].min(r[0] + 1.0), r[3].min(r[1] + 1.0)]
                }),
                _ => None,
            }
            .unwrap_or([0.0, 0.0, 1.0, 1.0]);
            Some((doc.material(id)?, rect))
        })
        .collect();
    let variation = |m: &scene::Material| m.custom_shader_variation.as_deref().unwrap_or("").to_ascii_uppercase();
    let (mat, rect) = lods.iter().copied().find(|(m, _)| variation(m).contains("BILLBOARD")).or(lods.first().copied()).ok_or("kein Material")?;
    let seasonal = variation(mat).contains("SEASONAL");
    let file = |id: Option<u32>| id.and_then(|i| doc.file(i)).map(|f| f.path.clone());
    let map = |name: &str| file(mat.custom_maps.iter().find(|c| c.name == name).map(|c| c.file_id));
    let diffuse = file(mat.diffuse_file).ok_or("Material ohne Diffuse")?;
    let [u0, v0, u1, v1] = rect;
    // Auflösung je Textur so wählen, dass der Ausschnitt etwa 2 × `size` Pixel hat (Billboards sind 8:1 breit)
    let max_for = |path: &Path| {
        resolve_texture_path(path)
            .and_then(|p| render::assets::dds_mips(&p))
            .map(|(w, h, _)| {
                let need = (2.0 * size as f32 / ((u1 - u0).max(1e-3) * w as f32 * 0.5)).max(2.0 * size as f32 / ((v1 - v0).max(1e-3) * h as f32 * 0.5));
                ((w.max(h) as f32 * need.min(1.0)).ceil() as u32).next_power_of_two()
            })
            .unwrap_or(2048)
            .clamp(16, 4096)
    };
    let color = Img::load(&diffuse, max_for(&diffuse))?;
    let mask = match if seasonal { map("mMaskMap") } else { map("alphaMap") } {
        Some(p) => Some(Img::load(&p, max_for(&p))?),
        None => None,
    };
    // Jahreszeiten-Atlas nur, wenn die Farbtextur doppelt so groß wie die Maske ist (Baumlaub); Foliage-Billboards
    // haben gleich große Texturen bzw. nur einen kleinen Farbfleck (decoBushEU: Diffuse 32², Maske 1024×128) [V].
    let seasonal_atlas = seasonal && mask.as_ref().is_some_and(|m| color.w >= 2 * m.w && color.h >= 2 * m.h);
    // Abtasten in der Auflösung der feineren Textur (Farbe oder Maske)
    let scale = if seasonal_atlas { 0.5 } else { 1.0 };
    let (tw, th) = match &mask {
        Some(m) if !seasonal_atlas => (color.w.max(m.w) as f32, color.h.max(m.h) as f32),
        _ => (color.w as f32 * scale, color.h as f32 * scale),
    };
    let w = (((u1 - u0) * tw).round() as usize).max(1);
    let h = (((v1 - v0) * th).round() as usize).max(1);
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let u = u0 + (x as f32 + 0.5) / w as f32 * (u1 - u0);
            let v = v0 + (y as f32 + 0.5) / h as f32 * (v1 - v0);
            let (rgb, a) = if seasonal_atlas {
                let (u, v) = (u.rem_euclid(1.0), v.rem_euclid(1.0));
                // 2×2-Jahreszeiten-Atlas: oben rechts Sommer, unten rechts Äste; Alpha = Maske R + G (wie der Renderer)
                let m = mask.as_ref().map_or([255, 0, 0, 255], |m| m.at(u, v));
                let summer = color.at(u * 0.5 + 0.5, v * 0.5);
                let branches = color.at(u * 0.5 + 0.5, v * 0.5 + 0.5);
                let leaves = (2.0 * m[1] as f32 / 255.0).min(1.0);
                let mix = |k: usize| (branches[k] as f32 * (1.0 - leaves) + summer[k] as f32 * leaves) as u8;
                ([mix(0), mix(1), mix(2)], (m[0] as u32 + m[1] as u32).min(255) as u8)
            } else {
                let c = color.at(u, v);
                let a = match &mask {
                    Some(m) if seasonal => {
                        let m = m.at(u, v);
                        (m[0] as u32 + m[1] as u32).min(255) as u8
                    }
                    Some(m) => m.at(u, v)[0],
                    None => c[3],
                };
                ([c[0], c[1], c[2]], a)
            };
            let i = (y * w + x) * 4;
            px[i..i + 3].copy_from_slice(&rgb);
            px[i + 3] = a;
        }
    }
    Ok(compose(&px, w, [0, 0, w, h], size))
}

/// Ausschnitt `[x, y, w, h]` aus `px` (Breite `stride`) auf die deckenden Pixel (Alpha ≥ 128) beschneiden, mittig
/// unten in ein Quadrat `size` einpassen (Box-Filter), Rest transparent.
pub fn compose(px: &[u8], stride: usize, [x0, y0, w, h]: [usize; 4], size: usize) -> Icon {
    let a = |x: usize, y: usize| px[((y0 + y) * stride + x0 + x) * 4 + 3];
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if a(x, y) >= 128 {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x + 1);
                b = b.max(y + 1);
            }
        }
    }
    if l >= r {
        (l, t, r, b) = (0, 0, w, h);
    }
    let (cw, ch) = (r - l, b - t);
    let scale = (size as f32 / cw.max(ch) as f32).min(4.0);
    let (ow, oh) = (((cw as f32 * scale).round() as usize).clamp(1, size), ((ch as f32 * scale).round() as usize).clamp(1, size));
    let (ox, oy) = ((size - ow) / 2, size - oh);
    let mut out = vec![0u8; size * size * 4];
    for y in 0..oh {
        for x in 0..ow {
            // Quellbereich dieses Zielpixels (Box), Farbe nach Alpha gewichtet
            let (sx0, sx1) = (l + x * cw / ow, (l + (x + 1) * cw / ow).max(l + x * cw / ow + 1));
            let (sy0, sy1) = (t + y * ch / oh, (t + (y + 1) * ch / oh).max(t + y * ch / oh + 1));
            let (mut c, mut al, mut n) = ([0u32; 3], 0u32, 0u32);
            for sy in sy0..sy1.min(t + ch) {
                for sx in sx0..sx1.min(l + cw) {
                    let i = ((y0 + sy) * stride + x0 + sx) * 4;
                    let aa = px[i + 3] as u32;
                    for k in 0..3 {
                        c[k] += px[i + k] as u32 * aa;
                    }
                    al += aa;
                    n += 1;
                }
            }
            let o = ((oy + y) * size + ox + x) * 4;
            if al > 0 {
                for k in 0..3 {
                    out[o + k] = (c[k] / al) as u8;
                }
                out[o + 3] = (al / n.max(1)) as u8;
            }
        }
    }
    Icon { size, rgba: out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_crops_to_opaque_pixels() {
        // 16×8, deckend nur ein 4×4-Block bei (4, 2) in Rot
        let (w, h) = (16, 8);
        let mut px = vec![0u8; w * h * 4];
        for y in 2..6 {
            for x in 4..8 {
                let i = (y * w + x) * 4;
                px[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        let icon = compose(&px, w, [0, 0, w, h], 8);
        assert_eq!(icon.rgba.len(), 8 * 8 * 4);
        // Block füllt das Quadrat (4 → 8, Faktor 2), komplett rot und deckend
        assert!(icon.rgba.chunks(4).all(|p| p == [255, 0, 0, 255]), "{:?}", &icon.rgba[..16]);
        // Ausschnitt ohne deckende Pixel: ganze Fläche, transparent
        let empty = compose(&vec![0u8; w * h * 4], w, [0, 0, w, h], 8);
        assert!(empty.rgba.chunks(4).all(|p| p[3] == 0));
    }

    /// Basegame: Weizen (Billboard harvestReady), Zwiebel, Deko-Busch, Stein → deckende Pflanze, nicht leer.
    #[test]
    #[ignore = "benötigt FS25"]
    fn basegame_plant_icons() {
        let paths = PathConfig::default();
        let dir = std::env::var("FOLIAGE_ICON_DIR").ok();
        for rel in ["wheat/wheat.xml", "onion/onion.xml", "sunflower/sunflower.xml", "decoBush/decoBushEU/decoBushEU.xml", "stone/stone.xml", "meadow/meadowUS/meadowUS.xml"] {
            let xml = paths.data_dir.join("foliage").join(rel);
            let icon = plant_icon(&xml, &paths, 96).unwrap_or_else(|e| panic!("{rel}: {e}"));
            let opaque = icon.rgba.chunks(4).filter(|p| p[3] >= 128).count() as f32 / (96.0 * 96.0);
            eprintln!("{rel}: {:.0} % deckend", opaque * 100.0);
            assert!(opaque > 0.02, "{rel}: Icon fast leer ({opaque})");
            if let Some(d) = &dir {
                let name = rel.rsplit('/').next().unwrap().trim_end_matches(".xml");
                let f = std::fs::File::create(Path::new(d).join(format!("{name}.png"))).unwrap();
                let mut e = png::Encoder::new(f, 96, 96);
                e.set_color(png::ColorType::Rgba);
                e.write_header().unwrap().write_image_data(&icon.rgba).unwrap();
            }
        }
        let x = FoliageXml::load(&paths.data_dir.join("foliage/wheat/wheat.xml")).unwrap();
        assert_eq!(icon_state(&x.layers[0].states).unwrap().name, "harvestReady");
    }
}

#[cfg(test)]
mod sweep {
    use super::*;

    /// Nutzer-Bug: manche Foliages (z. B. Mais) zeigen kein Icon. Jede Basegame-Foliage-XML muss ein sichtbares Icon
    /// liefern (mindestens 2 % deckend). `FOLIAGE_ICON_DIR` speichert alle Icons als PNG.
    #[test]
    #[ignore = "benötigt FS25"]
    fn every_basegame_foliage_has_an_icon() {
        let paths = PathConfig::default();
        let dir = std::env::var("FOLIAGE_ICON_DIR").ok();
        let mut bad = Vec::new();
        let all = scene::foliage_edit::basegame_foliage(&paths.data_dir);
        for t in &all {
            match plant_icon(&t.path, &paths, 96) {
                Ok(icon) => {
                    let opaque = icon.rgba.chunks(4).filter(|p| p[3] >= 128).count() as f32 / (96.0 * 96.0);
                    if opaque < 0.02 {
                        bad.push(format!("{}: nur {:.1} % deckend", t.filename, opaque * 100.0));
                    }
                    if let Some(d) = &dir {
                        let f = std::fs::File::create(Path::new(d).join(format!("{}.png", t.filename.trim_start_matches("$data/foliage/").replace('/', "_")))).unwrap();
                        let mut e = png::Encoder::new(f, 96, 96);
                        e.set_color(png::ColorType::Rgba);
                        e.write_header().unwrap().write_image_data(&icon.rgba).unwrap();
                    }
                }
                // Basegame-Fehler: shapeSource fehlt (mediumGroundPlants, meadowUSHigh, siehe docs/format/foliage.md)
                Err(e) if e.contains("os error 2") => eprintln!("{}: i3d fehlt im Basegame", t.filename),
                Err(e) => bad.push(format!("{}: {e}", t.filename)),
            }
        }
        assert!(bad.is_empty(), "{} von {} ohne Icon:\n{}", bad.len(), all.len(), bad.join("\n"));
    }
}
