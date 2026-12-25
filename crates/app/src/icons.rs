//! Shop-Bilder und Mod-Icons zeichnen und speichern (Fenster „Icons“ und `ge.renderIcon`). Einstellungen und Zielpfade:
//! [`scene::icon`], Bild: [`render::icon`], Bedienung: [`crate::panels::icons`].

mod shop;
use scene::icon::IconFile;
use std::path::PathBuf;

#[derive(Default)]
pub struct ShopCache {
    file: Option<IconFile>,
    config: Option<std::sync::Arc<crate::vehicle::Config>>,
    loading: Option<Receiver<Result<shop::Prepared, String>>>,
    ready: Option<shop::Prepared>,
    error: Option<String>,
}

impl ShopCache {
    fn prepare(
        &mut self,
        file: Option<&IconFile>,
        configs: &mut std::collections::HashMap<PathBuf, std::sync::Arc<crate::vehicle::Config>>,
        paths: &PathConfig,
        rs: &egui_wgpu::RenderState,
        ctx: &egui::Context,
    ) -> Result<bool, String> {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(scene)) => self.ready = Some(scene),
                Ok(Err(e)) => self.error = Some(e),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.error = Some("Shop-Szene konnte nicht geladen werden".into()),
                Err(_) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return Ok(false);
                }
            }
            self.loading = None;
        }
        let changed = file.is_some_and(|f| match (self.config.as_ref(), configs.get(&f.xml)) {
            (Some(old), Some(new)) => !std::sync::Arc::ptr_eq(old, new),
            _ => true,
        });
        // Klappstellung ändert nur die lokalen Transformationen, keine Materialien oder Geometrie.
        if changed && self.file.as_ref() == file {
            if let (Some(scene), Some(old), Some(next)) = (&mut self.ready, &self.config, file.and_then(|f| configs.get(&f.xml))) {
                if std::sync::Arc::ptr_eq(&old.xml, &next.xml) && old.groups.iter().map(|g| g.selected).eq(next.groups.iter().map(|g| g.selected)) {
                    scene.pose(next);
                    self.config = Some(next.clone());
                    return Ok(true);
                }
            }
        }
        if self.file.as_ref() != file || changed {
            *self = Self::default();
            if let Some(file) = file.cloned() {
                let config = match configs.entry(file.xml.clone()) {
                    std::collections::hash_map::Entry::Occupied(e) => e.get().clone(),
                    std::collections::hash_map::Entry::Vacant(e) => e.insert(std::sync::Arc::new(crate::vehicle::Config::load(&file.xml)?)).clone(),
                };
                self.config = Some(config.clone());
                self.file = Some(file.clone());
                let (tx, rx) = std::sync::mpsc::channel();
                self.loading = Some(rx);
                let (device, queue, paths, ctx) = (rs.device.clone(), rs.queue.clone(), paths.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(shop::Prepared::load(&file, &config, paths, &device, &queue));
                    ctx.request_repaint();
                });
                return Ok(false);
            }
        }
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        Ok(true)
    }
}

fn caption(image: &mut IconImage, text: &str) {
    use ab_glyph::{point, Font, FontRef, ScaleFont};
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let n = image.size;
    let font = FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).unwrap();
    let width = |size: f32| {
        let f = font.as_scaled(size);
        text.chars().map(|c| f.h_advance(f.glyph_id(c))).sum::<f32>()
    };
    let size = n as f32 * 0.12;
    let f = font.as_scaled(size * (n as f32 * 0.92 / width(size)).min(1.0));
    let mut x = (n as f32 - width(f.height())) * 0.5;
    for p in &mut image.pixels[n * (n * 85 / 100)..] {
        for c in &mut p[..3] {
            *c *= 0.18;
        }
        p[3] = 0.82 + p[3] * 0.18;
    }
    for c in text.chars() {
        let mut glyph = f.scaled_glyph(c);
        glyph.position = point(x, n as f32 * 0.925 + (f.ascent() + f.descent()) * 0.5);
        x += f.h_advance(glyph.id);
        if let Some(g) = font.outline_glyph(glyph) {
            let b = g.px_bounds();
            g.draw(|x, y, a| {
                let x = (x as i32 + b.min.x as i32) as usize;
                let y = (y as i32 + b.min.y as i32) as usize;
                if x < n && y < n {
                    for v in &mut image.pixels[y * n + x] {
                        *v += (1.0 - *v) * a;
                    }
                }
            });
        }
    }
}

fn grid(count: usize, n: usize, mut draw: impl FnMut(usize) -> Option<IconImage>) -> Option<IconImage> {
    let cols = (count as f32).sqrt().ceil() as usize;
    let rows = count.div_ceil(cols);
    let side = n / cols;
    let mut result = IconImage { size: n, pixels: vec![[0.0; 4]; n * n] };
    let mut any = false;
    for i in 0..count {
        let Some(tile) = draw(i) else { continue };
        any = true;
        let tile = tile.resize(side);
        let row = i / cols;
        let x = (n - (count - row * cols).min(cols) * side) / 2 + i % cols * side;
        let y = (n - rows * side) / 2 + row * side;
        for (dy, src) in tile.pixels.chunks_exact(side).enumerate() {
            let pos = (y + dy) * n + x;
            result.pixels[pos..pos + side].copy_from_slice(src);
        }
    }
    any.then_some(result)
}

use std::sync::mpsc::Receiver;

use eframe::{egui, egui_wgpu};
use render::assets::encode::{self, DdsFormat};
use render::glam::Vec2;
use render::icon::{IconImage, IconView};
use render::{IconTarget, SceneInstance};
use scene::icon::{Backdrop, IconJob, IconKind, IconOptions};
use scene::{NodeId, PathConfig};
use serde::{Deserialize, Serialize};

use crate::panels::icons::IconsState;
use crate::panels::widgets::Rgba;
use crate::panels::OpenMap;
use crate::viewport_render::ViewportResources;

/// Kantenlänge, in der die Vorschau gerendert wird.
const PREVIEW: u32 = 1024;
/// Kantenlänge des Bilds, das nur den Texturbedarf anmeldet.
const PRIME: u32 = 256;
/// Abstand der Vorschaubilder in Sekunden, solange sich die Szene ohne Zutun des Nutzers ändert (Texturen laden).
const PAUSE: f64 = 0.4;

/// Gespeicherte Einstellungen des Fensters, getrennt nach Art.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconSettings {
    pub kind: IconKind,
    store: IconOptions,
    #[serde(deserialize_with = "read_mod_options")]
    mod_icon: IconOptions,
    pub live: bool,
}

fn read_mod_options<'de, D: serde::Deserializer<'de>>(d: D) -> Result<IconOptions, D::Error> {
    let mut options = IconOptions::deserialize(d)?;
    let legacy = IconOptions { backdrop: Backdrop::Color([30, 44, 56]), ..IconOptions::preset(IconKind::Mod) };
    if options == legacy {
        options.backdrop = Backdrop::BaseMod;
    }
    Ok(options)
}

impl Default for IconSettings {
    fn default() -> Self {
        Self { kind: IconKind::Store, store: IconOptions::preset(IconKind::Store), mod_icon: IconOptions::preset(IconKind::Mod), live: true }
    }
}

impl IconSettings {
    pub fn options(&self) -> &IconOptions {
        match self.kind {
            IconKind::Store => &self.store,
            IconKind::Mod => &self.mod_icon,
        }
    }

    pub fn options_mut(&mut self) -> &mut IconOptions {
        match self.kind {
            IconKind::Store => &mut self.store,
            IconKind::Mod => &mut self.mod_icon,
        }
    }
}

/// Dateien, die gerade im Hintergrund komprimiert und geschrieben werden.
type Written = (Vec<PathBuf>, Result<(), String>);

#[derive(Default)]
pub struct Writer {
    running: Vec<Receiver<Written>>,
}

impl Writer {
    fn start(&mut self, ctx: &egui::Context, image: Rgba, files: Vec<(PathBuf, bool)>, paths: PathConfig, overwrite: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        crate::workers().spawn(move || {
            let names = files.iter().map(|f| f.0.clone()).collect();
            let result = encode_files(&image, &files).and_then(|f| scene::icon::write_files(&f, &paths, overwrite).map_err(|e| e.to_string()));
            let _ = tx.send((names, result));
            ctx.request_repaint();
        });
        self.running.push(rx);
    }

    fn poll(&mut self) -> Vec<Written> {
        let mut done = Vec::new();
        self.running.retain(|rx| match rx.try_recv() {
            Ok(w) => {
                done.push(w);
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        });
        done
    }

    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }
}

/// Dateiinhalte zu `(Pfad, DDS?)`. Deckende Icons werden DXT1 wie bei fast allen Mods, durchsichtige BC7.
fn encode_files((w, h, px): &Rgba, files: &[(PathBuf, bool)]) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let opaque = px.chunks_exact(4).all(|p| p[3] == 255);
    let format = if opaque { DdsFormat::Bc1 } else { DdsFormat::Bc7 };
    files
        .iter()
        .map(|(path, dds)| {
            let bytes = if *dds { encode::dds(*w, *h, px, format) } else { encode::png(*w, *h, px).map_err(|e| e.to_string())? };
            Ok((path.clone(), bytes))
        })
        .collect()
}

fn view(o: &IconOptions, (ground, turn): (f32, f32)) -> IconView {
    IconView {
        yaw: o.yaw().to_radians() + turn,
        elevation: -o.camera_x.to_radians(),
        fov: o.fov.to_radians(),
        light_yaw: o.light_side.to_radians(),
        light_elevation: o.light_height.to_radians(),
        sun_intensity: o.light,
        ambient: o.light,
        shadow: o.shadows.then_some(o.shadow_strength / 100.0),
        ground: (!o.auto_height).then_some(ground),
        margin: o.margin / 100.0,
        center: o.center,
        offset: Vec2::from(o.offset) / 100.0,
    }
}

fn base_mod_icon(size: usize) -> Result<IconImage, String> {
    let dds = assets::dds::decode(scene::new_mod::BASE_ICON, 0).map_err(|e| e.to_string())?;
    let rgba = dds.decode_level(0).map_err(|e| e.to_string())?;
    Ok(IconImage::from_rgba8(dds.width as usize, dds.height as usize, &rgba).resize(size))
}

// Ohne Fahrzeug-XML fehlt die Zuordnung. Nur typische Namen von Effekt-Shapes erkennen,
// kein Ausblenden ganzer Baugruppen und keine Änderung der Sichtbarkeit im Editor.
fn effect_shape(map: &scene::MapDocument, node: NodeId) -> bool {
    if map.kind(node) != scene::NodeKind::Shape {
        return false;
    }
    let name = map.document().get_raw(node, "name").unwrap_or("").trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    ["effect", "effectinside", "effects", "particleemitter", "particlesystem"]
        .iter()
        .any(|suffix| name.get(name.len().saturating_sub(suffix.len())..).is_some_and(|s| s.eq_ignore_ascii_case(suffix)))
}

/// Instanzen der Nodes samt Kindern (`nodes` leer: alle).
fn instances(o: &OpenMap, nodes: &[NodeId]) -> Vec<SceneInstance> {
    if nodes.is_empty() {
        let mut list = o.sync.instances.clone();
        let preview = o.sync.conditions().is_some();
        for (&node, &(start, count)) in &o.sync.node_slots {
            if preview {
                list[start as usize..(start + count) as usize].copy_from_slice(&o.sync.without_preview(&o.map, node));
            }
            if effect_shape(&o.map, node) {
                for instance in &mut list[start as usize..(start + count) as usize] {
                    instance.visible = false;
                }
            }
        }
        return list;
    }
    let mut seen = std::collections::HashSet::new();
    let shown = nodes.iter().flat_map(|&n| o.map.subtree(n)).copied().filter(|&n| seen.insert(n) && !effect_shape(&o.map, n));
    shown.flat_map(|n| o.sync.without_preview(&o.map, n)).collect()
}

/// Fertiges Bild in Ausgabegröße. Fehler nur bei einem unlesbaren Hintergrundbild, `Ok(None)` ohne sichtbares Mesh.
fn draw(
    shop: Option<&mut shop::Prepared>,
    rs: &egui_wgpu::RenderState,
    o: &OpenMap,
    nodes: &[NodeId],
    options: &IconOptions,
    render_size: u32,
) -> Result<Option<Rgba>, String> {
    let options = options.clone().sanitized();
    let n = options.size as usize;
    let background = match &options.backdrop {
        Backdrop::BaseMod => Some(base_mod_icon(n)?),
        Backdrop::Transparent => None,
        Backdrop::Color(c) => Some(IconImage::backdrop(n, *c)),
        Backdrop::Image(p) => {
            let (w, h, px) = render::assets::load_rgba(p, 4096).map_err(|e| format!("Hintergrundbild: {e}"))?;
            Some(IconImage::from_rgba8(w as usize, h as usize, &px).resize(n))
        }
    };

    let image = if let Some(shop) = shop {
        shop.render(&rs.device, &rs.queue, &options, render_size).map(|i| i.resize(n))
    } else {
        let mut r = rs.renderer.write();
        let Some(res) = r.callback_resources.get_mut::<ViewportResources>() else { return Ok(None) };
        let ViewportResources { scene, icon, .. } = res;
        let target = icon.get_or_insert_with(|| IconTarget::new(&rs.device, scene));
        let mut render =
            |nodes: &[NodeId], size| scene.render_icon(&rs.device, &rs.queue, target, &instances(o, nodes), &view(&options, o.map.icon_base(nodes)), size);
        if options.grid && nodes.len() > 1 {
            if nodes.len() > 36 {
                return Err("Für das Raster höchstens 36 Objekte auswählen.".into());
            }
            let size = (render_size / (nodes.len() as f32).sqrt().ceil() as u32).max(256);
            grid(nodes.len(), n, |i| render(&nodes[i..=i], size))
        } else {
            render(nodes, render_size).map(|i| i.resize(n))
        }
    };
    let Some(mut image) = image else { return Ok(None) };
    if let Some(b) = &background {
        image = image.over(b);
    }
    caption(&mut image, &options.caption);
    Ok(Some((options.size, options.size, image.to_rgba8())))
}

pub fn series(path: &std::path::Path, nodes: Vec<NodeId>, options: &IconOptions, count: usize) -> Vec<IconJob> {
    (0..count)
        .map(|i| {
            let mut options = options.clone();
            let mut path = path.to_owned();
            if count > 1 {
                let mut stem = path.file_stem().unwrap_or_default().to_owned();
                stem.push(format!("_{:03}.dds", i + 1));
                path.set_file_name(stem);
                options.camera_y = (options.camera_y - 360.0 * i as f32 / count as f32 + 180.0).rem_euclid(360.0) - 180.0;
            }
            IconJob { path, nodes: nodes.clone(), options, overwrite: false }
        })
        .collect()
}

fn names(files: &[PathBuf]) -> String {
    files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
}

/// Einmal je Bild nach dem Abgleich der Szene: Vorschau, Speichern, Aufträge aus Skripten. `ready`: Texturen, Referenzen
/// und Shader sind vollständig geladen.
pub fn update(st: &mut IconsState, open: Option<&OpenMap>, rs: Option<&egui_wgpu::RenderState>, ctx: &egui::Context, ready: bool) {
    let shown = std::mem::take(&mut st.shown);
    st.jobs.extend(scripting::take_icon_jobs());
    for (files, result) in st.writer.poll() {
        match result {
            Ok(()) => st.status.ok(format!("{} Datei(en) gespeichert: {}", files.len(), names(&files))),
            Err(e) => {
                st.save.clear();
                st.status.fail(format!("Icon nicht gespeichert: {e}"));
            }
        }
    }
    let (Some(o), Some(rs)) = (open, rs) else {
        st.jobs.clear();
        st.save.clear();
        st.primed = false;
        return;
    };
    // Zum Speichern muss alles geladen sein, sonst landeten Platzhalter im Icon.
    let work = !st.jobs.is_empty() || !st.save.is_empty();
    if !shown && !work {
        st.cache = ShopCache::default();
    }
    if st.refresh && !work && st.cache.loading.is_none() && st.cache.file.is_some() {
        if let Some(f) = &st.shop {
            if let Some(previous) = st.configs.remove(&f.xml) {
                if let Ok(mut next) = crate::vehicle::Config::load(&f.xml) {
                    next.pose = previous.pose;
                    for (g, old) in next.groups.iter_mut().zip(&previous.groups) {
                        if g.tag == old.tag && g.labels == old.labels {
                            g.selected = old.selected;
                        }
                    }
                    st.configs.insert(f.xml.clone(), std::sync::Arc::new(next));
                }
            }
        }
        st.cache = ShopCache::default();
        st.refresh = false;
        st.last = None;
        st.scene_changed = true;
    }
    if st.jobs.is_empty() && (work || shown) {
        let source = if work { st.save[0].1.as_ref() } else { st.shop.as_ref() };
        match st.cache.prepare(source, &mut st.configs, o.map.path_config(), rs, ctx) {
            Ok(false) => {
                st.preview = None;
                st.last = None;
                if !work {
                    st.refresh = true;
                }
                return;
            }
            Err(e) => {
                let failed = source.map(|f| f.xml.display().to_string()).unwrap_or_default();
                st.save.clear();
                st.status.fail(format!("{failed} – {e}"));
                st.refresh = false;
                st.empty = true;
                return;
            }
            Ok(true) => {}
        }
    }
    let ready = ready || (st.jobs.is_empty() && st.cache.ready.is_some());
    if work && !ready {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if work {
        if ready && !st.writer.busy() {
            next_job(st, rs, o, ctx);
            ctx.request_repaint();
        }
        // Die Vorschau würde den Texturbedarf des Auftrags überschreiben.
        st.scene_changed = true;
        st.was_ready = ready;
        return;
    }
    if ready && !st.was_ready {
        st.scene_changed = true;
    }
    st.was_ready = ready;
    if !shown {
        if std::mem::take(&mut st.holds_textures) {
            (st.preview, st.last) = (None, None);
            if let Some(res) = rs.renderer.write().callback_resources.get_mut::<ViewportResources>() {
                res.scene.clear_icon();
            }
        }
        return;
    }
    if st.shop.is_none() && st.only_selection && o.map.selection.nodes().is_empty() {
        st.last = None;
        st.preview = None;
        st.empty = false;
        return;
    }
    let key = (st.settings.options().clone(), st.nodes(o));
    let edited = st.last.as_ref() != Some(&key);
    if !(edited && st.settings.live || st.scene_changed && st.settings.live || st.refresh) {
        return;
    }
    let now = ctx.input(|i| i.time);
    if !edited && !st.refresh && now < st.next {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(st.next - now));
        return;
    }
    st.holds_textures = true;
    (st.scene_changed, st.refresh, st.next) = (false, false, now + PAUSE);
    let mut preview = key.0.clone();
    preview.size = preview.size.min(PREVIEW);
    match draw(st.cache.ready.as_mut(), rs, o, &key.1, &preview, PREVIEW.min(key.0.render_size)) {
        Ok(image) => {
            st.empty = image.is_none();
            st.preview = image.map(|(w, h, px)| {
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                ctx.load_texture("icon-preview", image, egui::TextureOptions::LINEAR)
            });
        }
        Err(e) => {
            st.preview = None;
            st.empty = false;
            st.status.fail(e);
        }
    }
    st.last = Some(key);
    ctx.request_repaint();
}

/// Ein Schritt des vordersten Auftrags. Der erste zeichnet klein und meldet damit den Texturbedarf an; gespeichert wird,
/// wenn danach alles geladen ist. Sonst hätte das Icon die groben Texturen, die dem Viewport reichen.
fn next_job(st: &mut IconsState, rs: &egui_wgpu::RenderState, o: &OpenMap, ctx: &egui::Context) {
    let (job, scripted) = match (st.jobs.first(), st.save.first()) {
        (Some(job), _) => (job.clone(), true),
        (None, Some((job, _))) => (job.clone(), false),
        (None, None) => return,
    };
    st.holds_textures = true;
    let exists = job.nodes.iter().all(|&n| o.map.is_node(n));
    let mut prime = job.options.clone();
    prime.size = PRIME;
    prime.backdrop = Backdrop::Transparent;
    prime.caption.clear();
    if exists
        && (scripted || st.cache.ready.is_none())
        && !std::mem::replace(&mut st.primed, true)
        && draw(None, rs, o, &job.nodes, &prime, PRIME).is_ok_and(|i| i.is_some())
    {
        return;
    }
    st.primed = false;
    if scripted {
        st.jobs.remove(0);
    } else {
        st.save.remove(0);
    }
    if exists {
        save(st, rs, o, job, ctx, scripted);
        if !scripted && !st.writer.busy() {
            st.save.clear();
        }
    } else {
        if !scripted {
            st.save.clear();
        }
        st.status.fail(format!("{}: Nodes gibt es nicht mehr", job.path.display()));
    }
}

fn save(st: &mut IconsState, rs: &egui_wgpu::RenderState, o: &OpenMap, job: IconJob, ctx: &egui::Context, scripted: bool) {
    let IconJob { path, nodes, options, overwrite } = &job;
    let overwrite = *overwrite;
    let paths = o.map.path_config().clone();
    let files = IconJob::outputs(path, options);
    if let Some(e) = files.iter().find_map(|(p, _)| scene::icon::check_target(p, &paths, overwrite).err()) {
        st.status.fail(format!("Icon nicht gespeichert: {e}"));
        return;
    }
    match draw(if scripted { None } else { st.cache.ready.as_mut() }, rs, o, nodes, options, options.render_size.max(options.size)) {
        Ok(Some(image)) => st.writer.start(ctx, image, files, paths, overwrite),
        Ok(None) => st.status.fail(format!("{}: nichts Sichtbares zum Zeichnen", path.display())),
        Err(e) => st.status.fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_icon_uses_assistant_dds() {
        assert_eq!(IconOptions::preset(IconKind::Mod).backdrop, Backdrop::BaseMod);
        let dds = assets::dds::decode(scene::new_mod::BASE_ICON, 0).unwrap();
        let pixels = base_mod_icon(dds.width as usize).unwrap().to_rgba8();
        assert_eq!(pixels, dds.decode_level(0).unwrap());
        assert!(pixels.chunks_exact(4).all(|p| p[3] == 255));
        if let Some(path) = std::env::var_os("BETTERGE_ICON_PROOF") {
            let path = PathBuf::from(path).with_file_name("icon-base.png");
            scene::icon::write_files(&[(path, encode::png(dds.width, dds.height, &pixels).unwrap())], &PathConfig::default(), true).unwrap();
        }
    }

    #[test]
    fn series_has_unique_views_and_targets() {
        let jobs = series(std::path::Path::new("x.v1.png"), vec![], &IconOptions::default(), 30);
        assert_eq!(jobs[29].path, PathBuf::from("x.v1_030.dds"));
        let angles: std::collections::HashSet<_> = jobs.iter().map(|j| j.options.camera_y.round() as i32).collect();
        assert_eq!(angles.len(), 30);
    }

    #[test]
    fn separate_tiles_and_caption() {
        let mut img = grid(3, 256, |i| Some(IconImage::backdrop(128, [if i == 0 { 255 } else { 0 }, 0, 0]))).unwrap();
        assert!(img.pixels[64 * 256 + 64][0] > 0.5);
        assert_eq!(img.pixels[64 * 256 + 192][0], 0.0);
        assert_eq!(img.pixels[160 * 256][3], 0.0);
        caption(&mut img, "Grüne Äcker");
        assert!(img.pixels[220 * 256..].iter().any(|p| p[1] > 0.8));
    }

    #[test]
    fn opaque_icons_become_dxt1_and_transparent_ones_bc7() {
        let files = [(PathBuf::from("a.dds"), true), (PathBuf::from("a.png"), false)];
        let format = |alpha: u8| {
            let out = encode_files(&(8, 8, [10, 20, 30, alpha].repeat(64)), &files).unwrap();
            assert_eq!(render::assets::load_texture_bytes(&out[1].1, &Default::default()).unwrap().mip_size(0), (8, 8));
            render::assets::dds::decode(&out[0].1, 0).unwrap().format
        };
        assert_eq!(format(255), render::assets::TexFormat::Bc1);
        assert_eq!(format(200), render::assets::TexFormat::Bc7);
    }

    #[test]
    fn camera_angles_match_the_giants_tool() {
        let v = view(&IconOptions::default(), (2.0, 0.0));
        // Kamera steht vorn links vom Motiv aus gesehen und etwas erhöht, das Objekt zeigt im Bild nach links.
        assert!((v.yaw.to_degrees() - 46.0).abs() < 1e-3 && (v.elevation.to_degrees() - 4.0).abs() < 1e-3);
        assert_eq!((v.ground, v.shadow), (Some(2.0), Some(0.2)));
        let auto = IconOptions { auto_height: true, shadows: false, ..Default::default() };
        assert_eq!((view(&auto, (2.0, 0.0)).ground, view(&auto, (2.0, 0.0)).shadow), (None, None));
    }
}
