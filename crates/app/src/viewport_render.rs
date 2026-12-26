//! Brücke zwischen egui (Paint-Callback) und dem `render`-Crate.
//!
//! Ablauf: Der Viewport-Tab fügt pro Frame einen [`ViewportCallback`] ein. In `prepare` rendert
//! der [`render::SceneRenderer`] in ein eigenes Offscreen-Ziel (HDR, MSAA, Reverse-Z-Tiefe) –
//! im selben Command-Encoder wie egui, vor dessen Pass. In `paint` wird das Ergebnis per
//! [`render::Blitter`] in den Rechteckbereich des Tabs im egui-Pass kopiert.

use eframe::egui_wgpu::{self, wgpu};
use render::{Blitter, CameraParams, RenderSettings, RenderStats, RenderTarget, RendererConfig, SceneRenderer};

/// GPU-Ressourcen des Viewports; liegen in `egui_wgpu::Renderer::callback_resources`.
pub struct ViewportResources {
    pub scene: SceneRenderer,
    /// Zielbilder für Shop-Bilder und Mod-Icons, erst bei Bedarf.
    pub icon: Option<render::IconTarget>,
    pub first_map_frame: Option<std::time::Instant>,
    target: RenderTarget,
    blitter: Blitter,
    blit_bind_group: wgpu::BindGroup,
    bound_generation: u64,
}

impl ViewportResources {
    /// Umgebungsbild des GIANTS Editors (`shared/default_env.dds` im Spielordner); ohne Datei ein Verlauf.
    pub fn load_environment(&mut self, rs: &egui_wgpu::RenderState, game_dir: &std::path::Path) {
        let path = game_dir.join("shared").join("default_env.dds");
        let cube = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| render::assets::dds::cube_map(&b).map_err(|e| e.to_string()));
        let result = match &cube {
            Ok(c) => self.scene.set_environment(&rs.device, &rs.queue, Some(c)),
            Err(e) => self.scene.set_environment(&rs.device, &rs.queue, None).and(Err(e.clone())),
        };
        if let Err(e) = result {
            tracing::warn!("{}", t!("Environment image {} not loaded, reflections show only a color gradient: {e}", path.display()));
        }
    }

    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let config = RendererConfig::default();
        let scene = SceneRenderer::new(&rs.device, &rs.queue, config);
        let target = RenderTarget::new(&rs.device, [64, 64], config.sample_count);
        // eframe zeichnet egui ohne MSAA und ohne Tiefenpuffer (NativeOptions-Standard).
        let blitter = Blitter::new(&rs.device, rs.target_format, 1, &target);
        let blit_bind_group = blitter.bind_group(&rs.device, &target);
        Self { first_map_frame: None, icon: None, scene, bound_generation: target.generation(), target, blitter, blit_bind_group }
    }
}

/// Pro Frame erzeugter Callback mit allen Daten, die der Renderer braucht.
pub struct ViewportCallback {
    pub size_px: [u32; 2],
    pub camera: CameraParams,
    pub settings: RenderSettings,
    /// Punkt-/Spotlichter der Szene.
    pub lights: std::sync::Arc<Vec<render::LocalLight>>,
    pub time: f32,
}

impl egui_wgpu::CallbackTrait for ViewportCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = resources.get_mut::<ViewportResources>() else {
            return Vec::new();
        };
        r.target.ensure_size(device, self.size_px);
        if r.target.generation() != r.bound_generation {
            r.blit_bind_group = r.blitter.bind_group(device, &r.target);
            r.bound_generation = r.target.generation();
        }
        r.scene.settings = self.settings;
        r.scene.viewport_height = self.size_px[1];
        if !std::sync::Arc::ptr_eq(&r.scene.lights, &self.lights) {
            r.scene.lights = self.lights.clone();
        }
        let started = std::time::Instant::now();
        r.scene.prepare(device, queue, &self.camera, self.time);
        r.scene.render_shadows(egui_encoder);
        r.scene.render(device, egui_encoder, &mut r.target);
        r.scene.set_frame_ms(started.elapsed().as_secs_f32() * 1e3);
        if let Some(started) = r.first_map_frame.take() {
            tracing::info!("{}", t!("First map frame prepared for the GPU after {} ms", started.elapsed().as_millis()));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: eframe::egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(r) = resources.get::<ViewportResources>() {
            r.blitter.draw(render_pass, &r.blit_bind_group);
        }
    }
}

/// Liest die Renderer-Statistik (für Overlay/Statusleiste).
pub fn stats(rs: &egui_wgpu::RenderState) -> RenderStats {
    rs.renderer.read().callback_resources.get::<ViewportResources>().map(|r| r.scene.stats()).unwrap_or_default()
}
