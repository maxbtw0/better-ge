//! Shop-Bilder und Mod-Icons zeichnen und speichern (Fenster „Icons“ und `ge.renderIcon`). Einstellungen und Zielpfade:
//! [`scene::icon`], Bild: [`render::icon`], Bedienung: [`crate::panels::icons`].

use std::path::PathBuf;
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
    mod_icon: IconOptions,
    pub live: bool,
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

/// Instanzen der Nodes samt Kindern (`nodes` leer: alle).
fn instances(o: &OpenMap, nodes: &[NodeId]) -> Vec<SceneInstance> {
    if nodes.is_empty() {
        return o.sync.instances.clone();
    }
    let mut seen = std::collections::HashSet::new();
    let slots = nodes.iter().flat_map(|&n| o.map.subtree(n)).filter(|&n| seen.insert(n)).filter_map(|n| o.sync.node_slots.get(&n));
    slots.flat_map(|&(first, count)| &o.sync.instances[first as usize..(first + count) as usize]).copied().collect()
}

/// Fertiges Bild in Ausgabegröße. Fehler nur bei einem unlesbaren Hintergrundbild, `Ok(None)` ohne sichtbares Mesh.
fn draw(rs: &egui_wgpu::RenderState, o: &OpenMap, nodes: &[NodeId], options: &IconOptions, render_size: u32) -> Result<Option<Rgba>, String> {
    let options = options.clone().sanitized();
    let n = options.size as usize;
    let background = match &options.backdrop {
        Backdrop::Transparent => None,
        Backdrop::Color(c) => Some(IconImage::backdrop(n, *c)),
        Backdrop::Image(p) => {
            let (w, h, px) = render::assets::load_rgba(p, 4096).map_err(|e| format!("Hintergrundbild: {e}"))?;
            Some(IconImage::from_rgba8(w as usize, h as usize, &px).resize(n))
        }
    };
    let list = instances(o, nodes);
    let mut r = rs.renderer.write();
    let Some(res) = r.callback_resources.get_mut::<ViewportResources>() else { return Ok(None) };
    let ViewportResources { scene, icon, .. } = res;
    let target = icon.get_or_insert_with(|| IconTarget::new(&rs.device, scene));
    let base = o.map.icon_base(nodes);
    let Some(image) = scene.render_icon(&rs.device, &rs.queue, target, &list, &view(&options, base), render_size) else { return Ok(None) };
    let mut image = image.resize(n);
    if let Some(b) = &background {
        image = image.over(b);
    }
    Ok(Some((options.size, options.size, image.to_rgba8())))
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
            Err(e) => st.status.fail(format!("Icon nicht gespeichert: {e}")),
        }
    }
    let (Some(o), Some(rs)) = (open, rs) else {
        st.jobs.clear();
        st.save = None;
        st.primed = false;
        return;
    };
    // Zum Speichern muss alles geladen sein, sonst landeten Platzhalter im Icon.
    let work = !st.jobs.is_empty() || st.save.is_some();
    if work && !ready {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if work {
        if ready {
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
    match draw(rs, o, &key.1, &key.0, PREVIEW.min(key.0.render_size)) {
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
    let (job, scripted) = match (st.jobs.first(), &st.save) {
        (Some(job), _) => (job.clone(), true),
        (None, Some((path, overwrite))) => (IconJob { path: path.clone(), nodes: st.nodes(o), options: st.settings.options().clone(), overwrite: *overwrite }, false),
        (None, None) => return,
    };
    st.holds_textures = true;
    let exists = job.nodes.iter().all(|&n| o.map.is_node(n));
    if exists && !std::mem::replace(&mut st.primed, true) && draw(rs, o, &job.nodes, &job.options, PRIME).is_ok_and(|i| i.is_some()) {
        return;
    }
    st.primed = false;
    if scripted {
        st.jobs.remove(0);
    } else {
        st.save = None;
    }
    if exists {
        save(st, rs, o, job, ctx);
    } else {
        st.status.fail(format!("{}: Nodes gibt es nicht mehr", job.path.display()));
    }
}

fn save(st: &mut IconsState, rs: &egui_wgpu::RenderState, o: &OpenMap, job: IconJob, ctx: &egui::Context) {
    let IconJob { path, nodes, options, overwrite } = &job;
    let overwrite = *overwrite;
    let paths = o.map.path_config().clone();
    let files = IconJob::outputs(path, options);
    if let Some(e) = files.iter().find_map(|(p, _)| scene::icon::check_target(p, &paths, overwrite).err()) {
        st.status.fail(format!("Icon nicht gespeichert: {e}"));
        return;
    }
    match draw(rs, o, nodes, options, options.render_size.max(options.size)) {
        Ok(Some(image)) => st.writer.start(ctx, image, files, paths, overwrite),
        Ok(None) => st.status.fail(format!("{}: nichts Sichtbares zum Zeichnen", path.display())),
        Err(e) => st.status.fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
