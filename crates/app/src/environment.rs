//! Umgebungsvorschau im Viewport: rechnet je Bild `scene::environment` in Renderer-Einstellungen um.
//!
//! Beim Ändern der Uhrzeit ändern sich nur Uniforms und das gemischte Umgebungsbild. Instanzen werden erst angefasst,
//! wenn eine Sichtbarkeitsmaske umschaltet (Tag/Nacht, Jahreszeit, Wetter). Die i3d bleibt unberührt.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui_wgpu::RenderState;
use render::day::DayPreview;
use render::glam::Vec3;
use scene::environment::View;

use crate::panels::viewport::ViewportState;
use crate::panels::OpenMap;
use crate::viewport_render::ViewportResources;

/// Beim Abspielen folgt das Schlaglicht der Sonne in Schritten dieser Größe (Grad): Jeder Schritt zeichnet alle
/// Schatten neu.
const LIGHT_STEP: f32 = 1.0;

#[derive(Default)]
pub struct EnvironmentPreview {
    active: bool,
    keys: HashMap<PathBuf, u64>,
    unreadable: HashSet<PathBuf>,
}

impl EnvironmentPreview {
    /// Vorschau von `o` in den Viewport übernehmen. Rückgabe: geänderte Slots.
    pub fn update(&mut self, o: &mut OpenMap, vp: &mut ViewportState, rs: &RenderState, res: &mut ViewportResources, playing: bool) -> Vec<u32> {
        let p = &o.map.environment().preview;
        vp.render_settings.weather[..3].copy_from_slice(&[p.wind, p.snow, p.wetness]);
        if p.enabled {
            o.map.ensure_environment();
        }
        let view = o.map.environment().preview.enabled.then(|| o.map.environment().view());
        let conditions = view.as_ref().map(|v| v.conditions);
        let mut slots = Vec::new();
        if o.sync.conditions() != conditions {
            slots = o.sync.set_conditions(&o.map, conditions);
        }
        if vp.light_conditions != conditions {
            crate::app::apply_lights(vp, &o.map);
        }
        match view {
            Some(v) => {
                let before = self.active.then_some(vp.render_settings.sun_direction).filter(|_| playing);
                apply(&mut vp.render_settings, &v, before);
                let mix: Vec<(u64, f32)> = v.probes.iter().filter_map(|(path, w)| Some((self.probe(path, rs, res)?, *w))).collect();
                res.scene.blend_day_probes(&rs.device, &rs.queue, &mix);
                self.active = true;
            }
            None if self.active => {
                self.active = false;
                vp.render_settings.day = None;
                res.scene.blend_day_probes(&rs.device, &rs.queue, &[]);
            }
            None => {}
        }
        slots
    }

    /// Schlüssel eines Umgebungsbildes im Renderer, lädt es bei Bedarf (rund 0,5 MB).
    fn probe(&mut self, path: &Path, rs: &RenderState, res: &mut ViewportResources) -> Option<u64> {
        if self.unreadable.contains(path) {
            return None;
        }
        let next = self.keys.len() as u64;
        let key = *self.keys.entry(path.to_path_buf()).or_insert(next);
        if !res.scene.has_day_probe(key) {
            let cube = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| render::assets::dds::cube_map(&b).map_err(|e| e.to_string()));
            if let Err(e) = cube.and_then(|c| res.scene.add_day_probe(&rs.device, &rs.queue, key, &c)) {
                tracing::warn!("{}", t!("Environment image {} not loaded: {e}", path.display()));
                self.unreadable.insert(path.to_path_buf());
                return None;
            }
        }
        Some(key)
    }
}

/// Licht und Himmel aus der Vorschau. `before`: bisherige Lichtrichtung, solange die Uhrzeit abgespielt wird.
fn apply(st: &mut render::RenderSettings, v: &View, before: Option<Vec3>) {
    let l = &v.light;
    st.background = render::Background::Sky;
    st.sun_direction = before.filter(|b| b.angle_between(l.light).to_degrees() < LIGHT_STEP).unwrap_or(l.light);
    st.sun_color = l.color;
    st.sun_intensity = 1.0;
    st.sun_shadows = l.color.max_element() > 1e-5;
    let range = |g: &scene::environment::lighting::GradingRange| [g.saturation, g.contrast, g.gamma, g.gain].map(|v| v.extend(1.0).to_array());
    let g = &l.grading;
    let ranges = [range(&g.shadows), range(&g.midtones), range(&g.highlights)];
    st.day = Some(DayPreview {
        exposure: l.exposure,
        auto_exposure: Some(render::exposure::AutoExposure { key: l.auto_exposure[0], min: l.auto_exposure[1], max: l.auto_exposure[2] }),
        grading: std::array::from_fn(|i| ranges[i / 4][i % 4]),
        shadows_max: g.shadows_max,
        highlights_min: g.highlights_min,
        season: v.season_state,
        wind_direction: v.wind_direction,
        cloud_edges: v.cloud_edges,
        clear_sky: v.clear_sky,
        fog: v.fog,
        sun: (l.sun, l.sun_brightness),
        moon: (l.moon, l.moon_brightness),
        rain: (v.precipitation.velocity, v.precipitation.amount.min(1.0)),
        flakes: v.precipitation.flakes,
        turbulence: v.precipitation.turbulence,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::environment::EnvironmentState;

    #[test]
    fn playing_moves_the_light_in_steps_but_the_sun_smoothly() {
        let mut env = EnvironmentState::default();
        let mut st = render::RenderSettings::default();
        env.preview.hour = 10.0;
        apply(&mut st, &env.view(), None);
        let (light, sun) = (st.sun_direction, st.day.unwrap().sun.0);
        env.preview.hour += 0.02;
        apply(&mut st, &env.view(), Some(light));
        assert_eq!(st.sun_direction, light, "Schatten bleiben gültig");
        assert_ne!(st.day.unwrap().sun.0, sun);
        env.preview.hour += 0.5;
        apply(&mut st, &env.view(), Some(light));
        assert_ne!(st.sun_direction, light);
    }

    #[test]
    fn grading_keeps_its_order() {
        let mut env = EnvironmentState::default();
        env.preview.hour = 12.0;
        let mut v = env.view();
        v.light.grading.midtones.gain = Vec3::splat(0.25);
        let mut st = render::RenderSettings::default();
        apply(&mut st, &v, None);
        assert_eq!(st.day.unwrap().grading[7][..3], [0.25; 3], "Mitten: Sättigung, Kontrast, Gamma, Verstärkung");
        assert_eq!(st.background, render::Background::Sky);
    }
}
