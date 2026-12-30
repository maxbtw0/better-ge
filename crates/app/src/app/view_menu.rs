//! Menü „Ansicht“ nach dem Vorbild des GIANTS Editors 10. Jeder (Unter-)Menüpunkt hat eine Funktion;
//! was Better GE (noch) nicht darstellen kann, steht ausgegraut mit Begründung im Tooltip da.
//! „Menü abtrennen“ öffnet das jeweilige Menü als schwebendes Fenster.

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use render::DebugView;

use super::{create_camera, BetterGeApp as App};
use crate::camera::EditorCamera;
use crate::view_options::QualityProfile;

/// Abtrennbare Teile des Ansicht-Menüs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPart {
    Main,
    Camera,
    Show,
    Physics,
    Pick,
    Profile,
    Debug,
    DebugMaterial,
    DebugLighting,
    DebugPerformance,
    DebugMisc,
}

impl ViewPart {
    fn title(self) -> &'static str {
        match self {
            ViewPart::Main => t!("View"),
            ViewPart::Camera => t!("Camera"),
            ViewPart::Show => t!("Show##menu"),
            ViewPart::Physics => t!("Physics selection"),
            ViewPart::Pick => t!("Selectable"),
            ViewPart::Profile => t!("Profile"),
            ViewPart::Debug => t!("Debug"),
            ViewPart::DebugMaterial => t!("Debug · Material"),
            ViewPart::DebugLighting => t!("Debug · Lighting"),
            ViewPart::DebugPerformance => t!("Debug · Performance"),
            ViewPart::DebugMisc => t!("Debug · Misc"),
        }
    }
}

const NOT_AVAILABLE: &str = i18n::tn!("Not available in Better GE: the renderer does not have this data or pass.");

/// Debug-Einträge wie im GE.
const DEBUG_MATERIAL: &[(&str, DebugView)] = &[
    (i18n::tn!("Show albedo"), DebugView::Albedo),
    (i18n::tn!("Show normals"), DebugView::Normals),
    (i18n::tn!("Show tangent space normals"), DebugView::TangentSpaceNormals),
    (i18n::tn!("Show smoothness"), DebugView::Smoothness),
    (i18n::tn!("Show metalness"), DebugView::Metalness),
    (i18n::tn!("Show ambient occlusion"), DebugView::AmbientOcclusion),
    (i18n::tn!("Show baked ambient occlusion"), DebugView::BakedAmbientOcclusion),
    (i18n::tn!("Show screen space ambient occlusion"), DebugView::ScreenSpaceAmbientOcclusion),
    (i18n::tn!("Show specular occlusion"), DebugView::SpecularOcclusion),
    (i18n::tn!("Show wetness"), DebugView::Wetness),
    (i18n::tn!("Visualize porosity"), DebugView::Porosity),
    (i18n::tn!("Show vertex color"), DebugView::VertexColor),
    (i18n::tn!("Show vertex alpha"), DebugView::VertexAlpha),
    (i18n::tn!("Visualize clear coat intensity"), DebugView::ClearCoatIntensity),
    (i18n::tn!("Visualize clear coat smoothness"), DebugView::ClearCoatSmoothness),
    (i18n::tn!("Visualize parallax height"), DebugView::ParallaxHeight),
    (i18n::tn!("Highlight parallax mapping"), DebugView::Parallax),
    (i18n::tn!("Highlight alpha test/blend"), DebugView::AlphaTestBlend),
    (i18n::tn!("Show custom 1"), DebugView::Custom1),
    (i18n::tn!("Show custom 2"), DebugView::Custom2),
];
const DEBUG_LIGHTING: &[(&str, DebugView)] = &[
    (i18n::tn!("Show diffuse lighting"), DebugView::DiffuseLighting),
    (i18n::tn!("Show specular lighting"), DebugView::SpecularLighting),
    (i18n::tn!("Show indirect lighting"), DebugView::IndirectLighting),
    (i18n::tn!("Show light grid"), DebugView::LightGrid),
    (i18n::tn!("Show shadow splits"), DebugView::ShadowSplits),
    (i18n::tn!("Show shadow casters"), DebugView::ShadowCasters),
];
const DEBUG_PERFORMANCE: &[(&str, DebugView)] = &[
    (i18n::tn!("Show triangle density"), DebugView::TriangleDensity),
    (i18n::tn!("Show shading rate"), DebugView::ShadingRate),
    (i18n::tn!("Visualize mesh LOD"), DebugView::MeshLod),
    (i18n::tn!("Show mip levels"), DebugView::MipLevels),
    (i18n::tn!("Show quad overdraw"), DebugView::QuadOverdraw),
    (i18n::tn!("Visualize alpha overdraw"), DebugView::AlphaOverdraw),
    (i18n::tn!("Visualize Z pass overdraw"), DebugView::ZPassOverdraw),
    (i18n::tn!("Visualize draw calls"), DebugView::DrawCalls),
];
const DEBUG_MISC: &[(&str, DebugView)] = &[
    (i18n::tn!("Show depth"), DebugView::Depth),
    (i18n::tn!("Show motion vectors"), DebugView::MotionVectors),
    (i18n::tn!("Show terrain slopes"), DebugView::TerrainSlopes),
];

/// Ob `view` in einer Debug-Gruppe liegt (für das Häkchen am Untermenü).
fn group_contains(group: &[(&str, DebugView)], view: DebugView) -> bool {
    group.iter().any(|(_, v)| *v == view)
}

/// Alles, was das Ansicht-Menü am Bild ändern kann.
type ViewSnapshot = (crate::view_options::ViewOptions, render::RenderSettings, bool);

fn view_snapshot(view: &crate::view_options::ViewOptions, rs: &render::RenderSettings, polycount: bool) -> ViewSnapshot {
    (*view, *rs, polycount)
}

/// Menüs und abgetrennte Menüfenster laufen (teils) nach dem Viewport; ohne Anforderung bliebe das alte Bild stehen.
fn repaint_on_change(ctx: &egui::Context, before: ViewSnapshot, after: ViewSnapshot) {
    if before != after {
        ctx.request_repaint();
    }
}

fn close(ui: &mut egui::Ui, torn: bool) {
    if !torn {
        ui.close();
    }
}

fn unavailable(ui: &mut egui::Ui, label: &str) {
    ui.add_enabled(false, egui::Button::new(label)).on_disabled_hover_text(i18n::tr(NOT_AVAILABLE));
}

impl App {
    pub(super) fn view_menu(&mut self, ui: &mut egui::Ui) {
        self.view_part(ViewPart::Main, ui, false);
    }

    /// Abgetrennte Menüs als schwebende Fenster.
    pub(super) fn torn_view_menus(&mut self, ctx: &egui::Context) {
        let parts = self.torn_menus.clone();
        for part in parts {
            let theme = self.panels.theme.clone();
            let id = egui::Id::new(("torn-view-menu", part as u8));
            let open = crate::dialog::info_window(ctx, id, part.title(), 280.0, true, &theme, |ui| {
                // Zeilen wie im angehefteten Menü: ohne Rahmen, über die volle Breite.
                egui::containers::menu::menu_style(ui.style_mut());
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| self.view_part(part, ui, true));
            });
            if !open {
                self.torn_menus.retain(|p| *p != part);
            }
        }
    }

    fn submenu(&mut self, ui: &mut egui::Ui, label: &str, part: ViewPart) {
        ui.menu_button(label, |ui| self.view_part(part, ui, false));
    }

    fn snapshot(&self) -> ViewSnapshot {
        let v = &self.panels.viewport;
        view_snapshot(&v.view, &v.render_settings, v.show_polycount)
    }

    fn view_part(&mut self, part: ViewPart, ui: &mut egui::Ui, torn: bool) {
        let before = self.snapshot();
        let mut changed = false;
        match part {
            ViewPart::Main => changed |= self.view_main(ui, torn),
            ViewPart::Camera => self.view_camera(ui, torn),
            ViewPart::Show => changed |= self.view_show(ui),
            ViewPart::Physics => changed |= self.view_physics(ui),
            ViewPart::Pick => changed |= self.view_pick(ui),
            ViewPart::Profile => changed |= self.view_profile(ui, torn),
            ViewPart::Debug => {
                let v = &mut self.panels.viewport.render_settings;
                if ui.radio(v.debug_view == DebugView::Standard, t!("Default")).clicked() {
                    v.debug_view = DebugView::Standard;
                    close(ui, torn);
                }
                let current = v.debug_view;
                for (label, group, sub) in [
                    ("Material", DEBUG_MATERIAL, ViewPart::DebugMaterial),
                    (t!("Lighting"), DEBUG_LIGHTING, ViewPart::DebugLighting),
                    (t!("Performance"), DEBUG_PERFORMANCE, ViewPart::DebugPerformance),
                    (t!("Misc"), DEBUG_MISC, ViewPart::DebugMisc),
                ] {
                    let label = if group_contains(group, current) { format!("{} {label}", icons::CHECK) } else { label.to_owned() };
                    self.submenu(ui, &label, sub);
                }
            }
            ViewPart::DebugMaterial => self.debug_group(ui, DEBUG_MATERIAL, torn),
            ViewPart::DebugLighting => self.debug_group(ui, DEBUG_LIGHTING, torn),
            ViewPart::DebugPerformance => self.debug_group(ui, DEBUG_PERFORMANCE, torn),
            ViewPart::DebugMisc => self.debug_group(ui, DEBUG_MISC, torn),
        }
        if !torn {
            ui.separator();
            if ui.button(t!("Detach menu")).clicked() {
                if !self.torn_menus.contains(&part) {
                    self.torn_menus.push(part);
                }
                ui.close();
            }
        }
        repaint_on_change(ui.ctx(), before, self.snapshot());
        if changed {
            self.persist();
        }
    }

    fn debug_group(&mut self, ui: &mut egui::Ui, group: &[(&str, DebugView)], torn: bool) {
        let features = self.panels.viewport.gpu_features;
        let v = &mut self.panels.viewport.render_settings;
        for (label, view) in group {
            let supported = view.supported(features);
            ui.add_enabled_ui(supported, |ui| {
                if ui.radio(v.debug_view == *view, i18n::tr(label)).on_disabled_hover_text(t!("GPU does not support this view")).clicked() {
                    // erneuter Klick schaltet zurück auf Standard (wie ein Umschalter im GE)
                    v.debug_view = if v.debug_view == *view { DebugView::Standard } else { *view };
                    close(ui, torn);
                }
            });
        }
    }

    fn view_main(&mut self, ui: &mut egui::Ui, torn: bool) -> bool {
        let mut changed = false;
        self.submenu(ui, t!("Camera"), ViewPart::Camera);
        let v = &mut self.panels.viewport;
        changed |= ui
            .checkbox(&mut v.view.framed_rotate, t!("Framed Rotate"))
            .on_hover_text(t!("Right mouse button without fly keys rotates around the last framed point (F) instead of the camera."))
            .changed();
        changed |= ui
            .checkbox(&mut v.view.first_person, t!("First person view"))
            .on_hover_text(t!("Camera stays at eye level ({} m) above the terrain.", crate::view_options::EYE_HEIGHT))
            .changed();
        changed |= ui
            .checkbox(&mut v.view.magnifier, t!("Pixel magnifier"))
            .on_hover_text(t!("Magnifies the pixels around the mouse pointer in the viewport (without filtering)."))
            .changed();
        ui.separator();
        let s = &mut v.render_settings;
        ui.add_enabled_ui(v.supports_wireframe, |ui| {
            if ui.radio(s.wireframe, t!("Wireframe")).on_disabled_hover_text(t!("GPU does not support wireframe")).clicked() {
                s.wireframe = true;
                changed = true;
                close(ui, torn);
            }
        });
        if ui.radio(!s.wireframe, t!("Shaded")).clicked() {
            s.wireframe = false;
            changed = true;
            close(ui, torn);
        }
        ui.separator();
        self.submenu(ui, t!("Show##menu"), ViewPart::Show);
        self.submenu(ui, t!("Selectable"), ViewPart::Pick);
        ui.separator();
        let v = &mut self.panels.viewport;
        changed |= ui.checkbox(&mut v.render_settings.show_grid, t!("Grid")).changed();
        changed |= ui.checkbox(&mut v.show_polycount, t!("Statistics")).changed();
        let mut taa = false;
        ui.add_enabled(false, egui::Checkbox::new(&mut taa, t!("Enable TAA")))
            .on_disabled_hover_text(t!("Better GE renders without temporal anti-aliasing (MSAA is always active)."));
        ui.separator();
        self.submenu(ui, t!("Profile"), ViewPart::Profile);
        self.submenu(ui, t!("Debug"), ViewPart::Debug);
        let v = &mut self.panels.viewport;
        let soft = v.render_settings.soft_shadows;
        if ui
            .button(t!("{}Toggle soft shadows", if soft { format!("{} ", icons::CHECK) } else { String::new() }))
            .on_hover_text(if soft { t!("Currently: soft shadows (PCF)") } else { t!("Currently: hard shadows") })
            .clicked()
        {
            v.render_settings.soft_shadows = !soft;
            changed = true;
            close(ui, torn);
        }
        changed
    }

    fn view_camera(&mut self, ui: &mut egui::Ui, torn: bool) {
        let active = self.active_camera.node();
        if let Some(open) = &mut self.panels.open {
            let cameras: Vec<_> = open.map.nodes_of_kind(scene::NodeKind::Camera).collect();
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for n in cameras {
                    let name = open.map.name(n);
                    if ui.radio(active == Some(n), name).on_hover_text(t!("Look through this camera (selects it).")).clicked() {
                        open.map.selection.set([n]);
                        close(ui, torn);
                    }
                }
            });
            ui.separator();
            if ui.button(t!("{} Create camera from current view", icons::VIDEO_CAMERA)).clicked() {
                if let Err(e) = create_camera(&mut open.map, self.panels.viewport.camera) {
                    tracing::error!("{}", t!("Create camera: {e}"));
                }
                close(ui, torn);
            }
        } else {
            ui.label(RichText::new(t!("No I3D loaded")).weak());
        }
        if ui.button(t!("{} Reset camera", icons::CROSSHAIR)).clicked() {
            self.panels.viewport.camera = EditorCamera::default();
            close(ui, torn);
        }
    }

    fn view_show(&mut self, ui: &mut egui::Ui) -> bool {
        let v = &mut self.panels.viewport;
        let sh = &mut v.view.show;
        let mut changed = false;
        changed |= ui.checkbox(&mut sh.lights, t!("Lights")).on_hover_text(t!("Light shape: point light = sphere (range), spot = cone (coneAngle), directional light = arrows.")).changed();
        changed |= ui.checkbox(&mut sh.audio, t!("Audio source")).on_hover_text(t!("Symbol and range of the audio sources.")).changed();
        changed |= ui
            .checkbox(&mut sh.physics, t!("Physics"))
            .on_hover_text(t!("Collision shapes within {} m as wireframe, as the game uses them: triangles for static bodies, otherwise the convex hull.", crate::physics_view::RADIUS))
            .changed();
        self.submenu(ui, t!("Physics selection"), ViewPart::Physics);
        let v = &mut self.panels.viewport;
        let sh = &mut v.view.show;
        changed |= ui.checkbox(&mut sh.bounding_volumes, t!("Shape BVs")).on_hover_text(t!("Bounding spheres of the selected shapes.")).changed();
        changed |= ui.checkbox(&mut sh.cameras, t!("Cameras")).changed();
        changed |= ui.checkbox(&mut sh.bones, t!("Bones")).on_hover_text(t!("Joints of the skins as bone symbols with a line to the parent bone.")).changed();
        changed |= ui.checkbox(&mut sh.nav_meshes, t!("Navigation Meshes")).on_hover_text(t!("Polygons of all navigation meshes. The selected one is always visible.")).changed();
        unavailable(ui, t!("Dynamics"));
        changed |= ui.checkbox(&mut sh.selected, t!("Selected")).on_hover_text(t!("Highlight the selection in the viewport.")).changed();
        unavailable(ui, t!("Occluders"));
        changed |= ui.checkbox(&mut v.render_settings.show_foliage, t!("Foliage")).changed();
        let sh = &mut v.view.show;
        changed |= ui.checkbox(&mut sh.spline_cvs, t!("Spline control points")).changed();
        changed |= ui.checkbox(&mut sh.spline_eps, t!("Spline Edit Points")).changed();
        changed |= ui.checkbox(&mut sh.notes, t!("Notes")).changed();
        changed |= ui
            .add_enabled(v.supports_wireframe, egui::Checkbox::new(&mut sh.terrain_wireframe, t!("Terrain wireframe")))
            .on_disabled_hover_text(t!("GPU does not support wireframe"))
            .changed();
        changed |= ui.checkbox(&mut sh.terrain_decals, t!("Terrain decals")).changed();
        changed
    }

    fn view_physics(&mut self, ui: &mut egui::Ui) -> bool {
        let sh = &mut self.panels.viewport.view.show;
        let before = *sh;
        let p = &mut sh.physics_parts;
        let mut all = None;
        ui.horizontal(|ui| {
            if ui.button(t!("Enable all")).clicked() {
                all = Some(true);
            }
            if ui.button(t!("Disable all")).clicked() {
                all = Some(false);
            }
        });
        if let Some(on) = all {
            *p = crate::view_options::PhysicsFlags { frames: on, aabbs: on, centers_of_mass: on, statics: on, dynamics: on, kinematics: on, triggers: on, on_top: p.on_top };
        }
        ui.separator();
        ui.checkbox(&mut p.frames, t!("Frames")).on_hover_text(t!("Local axes of the bodies (X red, Y green, Z blue)."));
        ui.checkbox(&mut p.aabbs, t!("Aabbs")).on_hover_text(t!("Axis-aligned bounding boxes."));
        ui.checkbox(&mut p.centers_of_mass, t!("Center of mass")).on_hover_text(t!("Center of mass of the convex hull."));
        ui.separator();
        for (on, label, color) in [
            (&mut p.statics, t!("Static"), crate::physics_view::STATIC),
            (&mut p.dynamics, t!("Dynamic"), crate::physics_view::DYNAMIC),
            (&mut p.kinematics, t!("Kinematic"), crate::physics_view::KINEMATIC),
            (&mut p.triggers, t!("Trigger"), crate::physics_view::TRIGGER),
        ] {
            ui.horizontal(|ui| {
                ui.checkbox(on, t!("Collision geometry {label}"));
                ui.label(RichText::new(icons::SQUARE).color(egui::Rgba::from_rgb(color[0], color[1], color[2])));
            });
        }
        ui.separator();
        ui.checkbox(&mut p.on_top, t!("Disable depth test")).on_hover_text(t!("Show hidden collisions through everything."));
        // Etwas auszuwählen, ohne dass etwas erscheint, wäre verwirrend.
        sh.physics |= before.physics_parts != sh.physics_parts && all != Some(false);
        before != *sh
    }

    fn view_pick(&mut self, ui: &mut egui::Ui) -> bool {
        let p = &mut self.panels.viewport.view.pick;
        let mut changed = false;
        changed |= ui.checkbox(&mut p.lights, t!("Lights")).changed();
        changed |= ui.checkbox(&mut p.audio, t!("Audio source")).changed();
        changed |= ui.checkbox(&mut p.cameras, t!("Cameras")).changed();
        changed |= ui.checkbox(&mut p.splines, t!("Splines")).on_hover_text(t!("Clicking the curve selects the spline.")).changed();
        changed |= ui.checkbox(&mut p.spline_cvs, t!("Spline control points")).changed();
        changed |= ui.checkbox(&mut p.spline_eps, t!("Spline Edit Points")).changed();
        changed |= ui.checkbox(&mut p.terrains, t!("Terrains")).changed();
        changed |= ui.checkbox(&mut p.meshes, t!("Meshes")).changed();
        changed |= ui.checkbox(&mut p.notes, t!("Notes")).changed();
        changed |= ui.checkbox(&mut p.non_renderable, t!("Not renderable")).on_hover_text(t!("nonRenderable shapes (e.g. collisions) selectable by click.")).changed();
        changed |= ui.checkbox(&mut p.bones, t!("Single weight nodes")).on_hover_text(t!("Bone symbols clickable in the viewport.")).changed();
        changed |= ui.checkbox(&mut p.terrain_decals, t!("Terrain decals")).changed();
        if !(p.lights || p.audio || p.cameras) {
            // nichts weiter: Symbole bleiben sichtbar, sind aber nicht klickbar
        }
        changed
    }

    fn view_profile(&mut self, ui: &mut egui::Ui, torn: bool) -> bool {
        self.sync_config();
        let current = self.config.active_profile();
        if current == QualityProfile::Custom {
            ui.label(RichText::new(t!("Currently: custom")).weak());
        }
        for p in QualityProfile::ALL {
            if ui.radio(current == p, p.label()).clicked() {
                self.apply_profile(p);
                close(ui, torn);
                return true;
            }
        }
        false
    }

    /// Profil anwenden: Werte in Konfiguration und Renderer, Texturen bei geänderter Größe neu laden.
    pub(super) fn apply_profile(&mut self, p: QualityProfile) {
        self.sync_config();
        let before = self.config.texture_max_size;
        p.apply(&mut self.config);
        let v = &mut self.panels.viewport;
        self.config.apply_to_render(&mut v.render_settings, v.supports_wireframe);
        if self.config.texture_max_size != before {
            self.reload_textures(Some(self.config.texture_max_size));
        }
        tracing::info!("{}", t!("Quality profile: {}", p.label()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nutzer-Bug: „Lichter“ im Menü eingeschaltet, Lichter erscheinen erst beim nächsten Ereignis. Das Menü
    /// (bzw. ein abgetrenntes Menüfenster) ändert den Zustand nach dem Zeichnen des Viewports; ohne neues Bild
    /// bleibt der alte Stand stehen. Jede Änderung der Ansicht muss deshalb ein neues Bild anfordern.
    #[test]
    fn view_changes_request_a_new_frame() {
        let ctx = egui::Context::default();
        let mut view = crate::view_options::ViewOptions::default();
        let mut rs = render::RenderSettings::default();
        let frame = |view: &mut crate::view_options::ViewOptions, rs: &mut render::RenderSettings, change: bool| {
            let out = ctx.run_ui(Default::default(), |ui| {
                let before = view_snapshot(view, rs, false);
                if change {
                    view.show.lights = !view.show.lights;
                }
                repaint_on_change(ui.ctx(), before, view_snapshot(view, rs, false));
            });
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        frame(&mut view, &mut rs, false);
        assert!(frame(&mut view, &mut rs, false) > std::time::Duration::from_secs(1), "ohne Änderung kein neues Bild");
        assert_eq!(frame(&mut view, &mut rs, true), std::time::Duration::ZERO, "Lichter an → sofort neu zeichnen");
        rs.debug_view = DebugView::Albedo;
        let before = view_snapshot(&view, &render::RenderSettings::default(), false);
        assert_ne!(before, view_snapshot(&view, &rs, false), "Debug-Ansicht zählt als Änderung");
    }

    #[test]
    fn every_available_debug_view_is_reachable_from_the_menu() {
        let all = [DEBUG_MATERIAL, DEBUG_LIGHTING, DEBUG_PERFORMANCE, DEBUG_MISC].concat();
        for v in DebugView::ALL.into_iter().filter(|v| *v != DebugView::Standard) {
            assert!(all.iter().any(|(_, x)| *x == v), "{v:?} fehlt im Menü");
        }
        for (i, (label, view)) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|(_, x)| x != view), "{label}: dieselbe Ansicht steht schon im Menü");
        }
        // Einträge wie im GE (Screenshots 10.0.x), ohne dessen doppelten Draw-Call-Eintrag
        assert_eq!(DEBUG_MATERIAL.len(), 20);
        assert_eq!(DEBUG_LIGHTING.len(), 6);
        assert_eq!(DEBUG_PERFORMANCE.len(), 8);
        assert_eq!(DEBUG_MISC.len(), 3);
    }
}
