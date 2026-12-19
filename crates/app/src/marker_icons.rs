//! FS25-Trigger-Marker als Bild: Die Marker-i3d (`$data/shared/assets/marker/markerIcon*.i3d`) ist ein Quad mit
//! Ausschnitt aus einem Icon-Atlas (Emissivemap, glowShader `additive_billboard_pulsating`). Für den Viewport
//! werden Quad-Größe, Höhe und UV-Ausschnitt gelesen und der Atlas als egui-Textur geladen; gezeichnet wird ein
//! Billboard über dem Marker-Node, additiv wie im Spiel (vormultipliziertes Alpha 0).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle, TextureOptions};
use render::glam::{Vec2, Vec3};
use scene::{MapDocument, NodeKind, OpenOptions};

#[derive(Clone)]
pub struct MarkerIcon {
    pub texture: TextureHandle,
    /// UV-Ausschnitt im Atlas.
    pub uv: Rect,
    /// Mitte des Quads relativ zum Marker-Node.
    pub offset: Vec3,
    /// Kantenlänge des Quads in Metern.
    pub size: f32,
}

/// Geladene Marker-Symbole (je Dateiname der Marker-i3d) und Atlanten (je Texturpfad).
#[derive(Default)]
pub struct MarkerIcons {
    icons: HashMap<String, Option<MarkerIcon>>,
    atlases: HashMap<PathBuf, Option<TextureHandle>>,
}

impl MarkerIcons {
    /// Symbol einer Marker-i3d (`filename` wie in der XML, z. B. `$data/…/markerIconMilk.i3d`).
    pub fn get(&mut self, ctx: &egui::Context, map: &MapDocument, filename: &str) -> Option<MarkerIcon> {
        if !self.icons.contains_key(filename) {
            let icon = self.load(ctx, map, filename).map_err(|e| tracing::warn!("Marker-Symbol {filename}: {e}")).ok();
            self.icons.insert(filename.to_string(), icon);
        }
        self.icons.get(filename).cloned().flatten()
    }

    fn load(&mut self, ctx: &egui::Context, map: &MapDocument, filename: &str) -> Result<MarkerIcon, String> {
        let path = map.resolve_path(filename);
        let doc = MapDocument::open_with(&path, OpenOptions { paths: map.path_config().clone(), load_shapes: true }).map_err(|e| e.to_string())?;
        let shape = doc.nodes().iter().copied().find(|&n| doc.kind(n) == NodeKind::Shape).ok_or("kein Shape")?;
        let id: u32 = doc.attr(shape, "shapeId").and_then(|v| v.trim().parse().ok()).ok_or("ohne shapeId")?;
        let Some(shapes::Entity::Mesh(mesh)) = doc.shape_entity(id) else { return Err("Mesh fehlt".into()) };
        let (lo, hi) = bounds3(&mesh.positions).ok_or("leeres Mesh")?;
        let uvs = mesh.uvs[0].as_ref().ok_or("ohne UVs")?;
        let (uv_lo, uv_hi) = bounds2(uvs).ok_or("ohne UVs")?;
        let world = doc.world_matrix(shape).ok_or("keine Matrix")?;
        let offset = world.transform_point3((lo + hi) * 0.5);
        let ext = (hi - lo).abs();
        let size = ext.max_element().max(0.05);
        // Emissivemap (sonst Diffuse) des ersten Materials
        let mat_id: u32 = doc.attr(shape, "materialIds").and_then(|v| v.split(',').next()?.trim().parse().ok()).ok_or("ohne Material")?;
        let mat = doc.materials().iter().find(|m| m.material_id == mat_id).ok_or("Material fehlt")?;
        let file_id = mat.emissive_file.or(mat.diffuse_file).ok_or("Material ohne Textur")?;
        let tex_path = doc.file(file_id).map(|f| f.path.clone()).ok_or("Texturdatei fehlt")?;
        let texture = self.atlas(ctx, &tex_path).ok_or_else(|| format!("Textur {} nicht lesbar", tex_path.display()))?;
        // UV-Ursprung unten links (GIANTS), Bildzeilen von oben
        let uv = Rect::from_min_max(egui::pos2(uv_lo.x, 1.0 - uv_hi.y), egui::pos2(uv_hi.x, 1.0 - uv_lo.y));
        Ok(MarkerIcon { texture, uv, offset, size })
    }

    fn atlas(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        if let Some(t) = self.atlases.get(path) {
            return t.clone();
        }
        let tex = load_additive(ctx, path).map_err(|e| tracing::warn!("Marker-Atlas {}: {e}", path.display())).ok();
        self.atlases.insert(path.to_path_buf(), tex.clone());
        tex
    }
}

/// Textur laden (PNG-Pfad → DDS daneben) und für additives Zeichnen umrechnen: Farbe bleibt, Alpha 0.
fn load_additive(ctx: &egui::Context, path: &Path) -> Result<TextureHandle, String> {
    let file = assets::resolve_texture_path(path).ok_or("Datei fehlt")?;
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let (w, h, rgba) = if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")) {
        let data = assets::dds::decode(&bytes, 0).map_err(|e| e.to_string())?;
        let (w, h) = data.mip_size(0);
        (w, h, data.decode_level(0).map_err(|e| e.to_string())?)
    } else {
        assets::decode_png(&bytes).map_err(|e| e.to_string())?
    };
    let pixels = rgba
        .chunks_exact(4)
        .map(|p| {
            // additiv: Farbe × Alpha, Deckkraft 0 (egui mischt vormultipliziert)
            let a = p[3] as u32;
            let c = |v: u8| ((v as u32 * a) / 255) as u8;
            Color32::from_rgba_premultiplied(c(p[0]), c(p[1]), c(p[2]), 0)
        })
        .collect();
    let image = ColorImage { size: [w as usize, h as usize], pixels, source_size: egui::vec2(w as f32, h as f32) };
    Ok(ctx.load_texture(format!("marker:{}", file.display()), image, TextureOptions::LINEAR))
}

fn bounds3(p: &[[f32; 3]]) -> Option<(Vec3, Vec3)> {
    let mut it = p.iter().map(|&v| Vec3::from(v));
    let f = it.next()?;
    Some(it.fold((f, f), |(a, b), v| (a.min(v), b.max(v))))
}

fn bounds2(p: &[[f32; 2]]) -> Option<(Vec2, Vec2)> {
    let mut it = p.iter().map(|&v| Vec2::from(v));
    let f = it.next()?;
    Some(it.fold((f, f), |(a, b), v| (a.min(v), b.max(v))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Alle 16 Basegame-Symbole laden: Quad über dem Node, eigener Ausschnitt im gemeinsamen Atlas.
    #[test]
    #[ignore]
    fn loads_basegame_marker_icons() {
        let doc = i3dxml::Document::parse("<i3D><Files/><Scene/></i3D>").unwrap();
        let map = MapDocument::from_document(doc, Some("D:/x/t.i3d".into()), scene::PathConfig::default());
        let ctx = egui::Context::default();
        let mut icons = MarkerIcons::default();
        let mut uvs = Vec::new();
        for name in scene::placeable::markers::MARKER_ICONS {
            let file = scene::placeable::markers::marker_file(name);
            let icon = icons.get(&ctx, &map, &file).unwrap_or_else(|| panic!("{file}"));
            assert!(icon.size > 0.1 && icon.size < 3.0, "{name}: {}", icon.size);
            assert!((icon.offset.y - 1.0).abs() < 0.2, "{name}: {:?}", icon.offset);
            assert!(icon.uv.min.x >= -0.01 && icon.uv.max.y <= 1.01 && icon.uv.width() < 0.9, "{name}: {:?}", icon.uv);
            uvs.push(icon.uv);
        }
        assert_eq!(icons.atlases.len(), 1, "ein gemeinsamer Atlas");
        uvs.dedup();
        assert!(uvs.len() > 10, "eigene Ausschnitte: {uvs:?}");
    }
}
