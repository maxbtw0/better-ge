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
            ViewPart::Main => "Ansicht",
            ViewPart::Camera => "Kamera",
            ViewPart::Show => "Anzeigen",
            ViewPart::Physics => "Physikalische Auswahl",
            ViewPart::Pick => "Auswählbar",
            ViewPart::Profile => "Profil",
            ViewPart::Debug => "Debug",
            ViewPart::DebugMaterial => "Debug · Material",
            ViewPart::DebugLighting => "Debug · Beleuchtung",
            ViewPart::DebugPerformance => "Debug · Leistung",
            ViewPart::DebugMisc => "Debug · Misc",
        }
    }
}

const NOT_AVAILABLE: &str = "In Better GE nicht verfügbar: der Renderer hat diese Daten bzw. diesen Pass nicht.";

/// Debug-Einträge wie im GE.
const DEBUG_MATERIAL: &[(&str, DebugView)] = &[
    ("Albedo anzeigen", DebugView::Albedo),
    ("Normals anzeigen", DebugView::Normals),
    ("Tangent Space Normals anzeigen", DebugView::TangentSpaceNormals),
    ("Smoothness anzeigen", DebugView::Smoothness),
    ("Metalness anzeigen", DebugView::Metalness),
    ("Ambient Occlusion anzeigen", DebugView::AmbientOcclusion),
    ("Baked Ambient Occlusion anzeigen", DebugView::BakedAmbientOcclusion),
    ("Screen Space Ambient Occlusion anzeigen", DebugView::ScreenSpaceAmbientOcclusion),
    ("Specular Occlusion anzeigen", DebugView::SpecularOcclusion),
    ("Nässe anzeigen", DebugView::Wetness),
    ("Porosität visualisieren", DebugView::Porosity),
    ("Vertex Color anzeigen", DebugView::VertexColor),
    ("Vertex Alpha anzeigen", DebugView::VertexAlpha),
    ("Visualisierung der Intensität des Klarlacks", DebugView::ClearCoatIntensity),
    ("Visualisierung der Glätte des Klarlacks", DebugView::ClearCoatSmoothness),
    ("Visualisierung der Parallaxenhöhe", DebugView::ParallaxHeight),
    ("Parallax Mapping hervorheben", DebugView::Parallax),
    ("Alpha-Test/Blend hervorheben", DebugView::AlphaTestBlend),
    ("Custom 1 anzeigen", DebugView::Custom1),
    ("Custom 2 anzeigen", DebugView::Custom2),
];
const DEBUG_LIGHTING: &[(&str, DebugView)] = &[
    ("Diffuse Lighting anzeigen", DebugView::DiffuseLighting),
    ("Specular Lighting anzeigen", DebugView::SpecularLighting),
    ("Indirect Lighting anzeigen", DebugView::IndirectLighting),
    ("Light Grid anzeigen", DebugView::LightGrid),
    ("Shadow Splits anzeigen", DebugView::ShadowSplits),
    ("Shadow Casters anzeigen", DebugView::ShadowCasters),
];
const DEBUG_PERFORMANCE: &[(&str, DebugView)] = &[
    ("Triangle Density anzeigen", DebugView::TriangleDensity),
    ("Shading Rate anzeigen", DebugView::ShadingRate),
    ("Mesh LOD visualisieren", DebugView::MeshLod),
    ("Mip Levels anzeigen", DebugView::MipLevels),
    ("Quad Overdraw anzeigen", DebugView::QuadOverdraw),
    ("Alpha-Überzeichnung visualisieren", DebugView::AlphaOverdraw),
    ("Visualisierung der ZPass-Überzeichnung", DebugView::ZPassOverdraw),
    ("Draw-Calls visualisieren", DebugView::DrawCalls),
];
const DEBUG_MISC: &[(&str, DebugView)] = &[
    ("Depth anzeigen", DebugView::Depth),
    ("Motion Vectors anzeigen", DebugView::MotionVectors),
    ("Terrain Slopes anzeigen", DebugView::TerrainSlopes),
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
    ui.add_enabled(false, egui::Button::new(label)).on_disabled_hover_text(NOT_AVAILABLE);
}

impl App {
    pub(super) fn view_menu(&mut self, ui: &mut egui::Ui) {
        self.view_part(ViewPart::Main, ui, false);
    }

    /// Abgetrennte Menüs als schwebende Fenster.
    pub(super) fn torn_view_menus(&mut self, ctx: &egui::Context) {
        let parts = self.torn_menus.clone();
        for part in parts {
            let mut open = true;
            egui::Window::new(part.title())
                .id(egui::Id::new(("torn-view-menu", part as u8)))
                .open(&mut open)
                .resizable(false)
                .collapsible(true)
                .show(ctx, |ui| self.view_part(part, ui, true));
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
                if ui.radio(v.debug_view == DebugView::Standard, "Standard").clicked() {
                    v.debug_view = DebugView::Standard;
                    close(ui, torn);
                }
                let current = v.debug_view;
                for (label, group, sub) in [
                    ("Material", DEBUG_MATERIAL, ViewPart::DebugMaterial),
                    ("Beleuchtung", DEBUG_LIGHTING, ViewPart::DebugLighting),
                    ("Leistung", DEBUG_PERFORMANCE, ViewPart::DebugPerformance),
                    ("Misc", DEBUG_MISC, ViewPart::DebugMisc),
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
            if ui.button("Menü abtrennen").clicked() {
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
                if ui.radio(v.debug_view == *view, *label).on_disabled_hover_text("GPU unterstützt diese Ansicht nicht").clicked() {
                    // erneuter Klick schaltet zurück auf Standard (wie ein Umschalter im GE)
                    v.debug_view = if v.debug_view == *view { DebugView::Standard } else { *view };
                    close(ui, torn);
                }
            });
        }
    }

    fn view_main(&mut self, ui: &mut egui::Ui, torn: bool) -> bool {
        let mut changed = false;
        self.submenu(ui, "Kamera", ViewPart::Camera);
        let v = &mut self.panels.viewport;
        changed |= ui
            .checkbox(&mut v.view.framed_rotate, "Framed Rotate")
            .on_hover_text("Rechte Maustaste ohne Flugtasten dreht um den zuletzt gerahmten Punkt (F) statt um die Kamera.")
            .changed();
        changed |= ui
            .checkbox(&mut v.view.first_person, "Egoperspektive")
            .on_hover_text(format!("Kamera bleibt in Augenhöhe ({} m) über dem Terrain.", crate::view_options::EYE_HEIGHT))
            .changed();
        changed |= ui
            .checkbox(&mut v.view.magnifier, "Pixel-Lupenmodus")
            .on_hover_text("Vergrößert die Pixel um den Mauszeiger im Viewport (ohne Filterung).")
            .changed();
        ui.separator();
        let s = &mut v.render_settings;
        ui.add_enabled_ui(v.supports_wireframe, |ui| {
            if ui.radio(s.wireframe, "Wireframe").on_disabled_hover_text("GPU unterstützt kein Drahtgitter").clicked() {
                s.wireframe = true;
                changed = true;
                close(ui, torn);
            }
        });
        if ui.radio(!s.wireframe, "Schattiert").clicked() {
            s.wireframe = false;
            changed = true;
            close(ui, torn);
        }
        ui.separator();
        self.submenu(ui, "Anzeigen", ViewPart::Show);
        self.submenu(ui, "Auswählbar", ViewPart::Pick);
        ui.separator();
        let v = &mut self.panels.viewport;
        changed |= ui.checkbox(&mut v.render_settings.show_grid, "Gitter").changed();
        changed |= ui.checkbox(&mut v.show_polycount, "Polyanzahl").changed();
        let mut taa = false;
        ui.add_enabled(false, egui::Checkbox::new(&mut taa, "TAA aktivieren"))
            .on_disabled_hover_text("Better GE rendert ohne temporales Anti-Aliasing (MSAA ist fest aktiv).");
        ui.separator();
        self.submenu(ui, "Profil", ViewPart::Profile);
        self.submenu(ui, "Debug", ViewPart::Debug);
        let v = &mut self.panels.viewport;
        let soft = v.render_settings.soft_shadows;
        if ui
            .button(format!("{}Weiche Schatten umschalten", if soft { "✔ " } else { "" }))
            .on_hover_text(if soft { "Aktuell: weiche Schatten (PCF)" } else { "Aktuell: harte Schatten" })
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
                    if ui.radio(active == Some(n), name).on_hover_text("Durch diese Kamera schauen (wählt sie aus).").clicked() {
                        open.map.selection.set([n]);
                        close(ui, torn);
                    }
                }
            });
            ui.separator();
            if ui.button(format!("{} Kamera aus aktueller Ansicht erstellen", icons::VIDEO_CAMERA)).clicked() {
                if let Err(e) = create_camera(&mut open.map, self.panels.viewport.camera) {
                    tracing::error!("Kamera erstellen: {e}");
                }
                close(ui, torn);
            }
        } else {
            ui.label(RichText::new("Keine Map geladen").weak());
        }
        if ui.button(format!("{} Kamera zurücksetzen", icons::CROSSHAIR)).clicked() {
            self.panels.viewport.camera = EditorCamera::default();
            close(ui, torn);
        }
    }

    fn view_show(&mut self, ui: &mut egui::Ui) -> bool {
        let v = &mut self.panels.viewport;
        let sh = &mut v.view.show;
        let mut changed = false;
        changed |= ui.checkbox(&mut sh.lights, "Lichter").on_hover_text("Lichtform: Punktlicht = Kugel (range), Spot = Kegel (coneAngle), Richtungslicht = Pfeile.").changed();
        changed |= ui.checkbox(&mut sh.audio, "Audio Quelle").on_hover_text("Symbol und Reichweite (range) der Audioquellen.").changed();
        changed |= ui
            .checkbox(&mut sh.physics, "Physik")
            .on_hover_text(format!("Kollisionsformen im Umkreis von {} m als Drahtgitter, wie sie das Spiel verwendet: Dreiecke bei statischen Körpern, sonst die konvexe Hülle.", crate::physics_view::RADIUS))
            .changed();
        self.submenu(ui, "Physikalische Auswahl", ViewPart::Physics);
        let v = &mut self.panels.viewport;
        let sh = &mut v.view.show;
        changed |= ui.checkbox(&mut sh.bounding_volumes, "Form BVs").on_hover_text("Bounding-Kugeln der ausgewählten Shapes.").changed();
        changed |= ui.checkbox(&mut sh.cameras, "Kameras").changed();
        changed |= ui.checkbox(&mut sh.bones, "Bones").on_hover_text("Gelenke der Skins als Knochen-Symbol mit Linie zum Eltern-Bone.").changed();
        changed |= ui.checkbox(&mut sh.nav_meshes, "Navigation Meshes").on_hover_text("Polygone aller Navigationsmeshes. Das ausgewählte ist immer zu sehen.").changed();
        unavailable(ui, "Dynamik");
        changed |= ui.checkbox(&mut sh.selected, "Ausgewählt").on_hover_text("Auswahl im Viewport hervorheben.").changed();
        unavailable(ui, "Occluders");
        changed |= ui.checkbox(&mut v.render_settings.show_foliage, "Foliage").changed();
        let sh = &mut v.view.show;
        changed |= ui.checkbox(&mut sh.spline_cvs, "Spline-Kontrollpunkte").changed();
        changed |= ui.checkbox(&mut sh.spline_eps, "Spline Edit Points").changed();
        changed |= ui.checkbox(&mut sh.notes, "Notizen").changed();
        changed |= ui
            .add_enabled(v.supports_wireframe, egui::Checkbox::new(&mut sh.terrain_wireframe, "Terrain Drahtgitter"))
            .on_disabled_hover_text("GPU unterstützt kein Drahtgitter")
            .changed();
        changed |= ui.checkbox(&mut sh.terrain_decals, "Terrain-Decals").changed();
        changed
    }

    fn view_physics(&mut self, ui: &mut egui::Ui) -> bool {
        let sh = &mut self.panels.viewport.view.show;
        let before = *sh;
        let p = &mut sh.physics_parts;
        let mut all = None;
        ui.horizontal(|ui| {
            if ui.button("Alle aktivieren").clicked() {
                all = Some(true);
            }
            if ui.button("Alle deaktivieren").clicked() {
                all = Some(false);
            }
        });
        if let Some(on) = all {
            *p = crate::view_options::PhysicsFlags { frames: on, aabbs: on, centers_of_mass: on, statics: on, dynamics: on, kinematics: on, triggers: on, on_top: p.on_top };
        }
        ui.separator();
        ui.checkbox(&mut p.frames, "Frames").on_hover_text("Lokale Achsen der Körper (X rot, Y grün, Z blau).");
        ui.checkbox(&mut p.aabbs, "Aabbs").on_hover_text("Achsenparallele Hüllquader.");
        ui.checkbox(&mut p.centers_of_mass, "Massenmittelpunkt").on_hover_text("Schwerpunkt der konvexen Hülle.");
        ui.separator();
        for (on, label, color) in [
            (&mut p.statics, "Statisch", crate::physics_view::STATIC),
            (&mut p.dynamics, "Dynamisch", crate::physics_view::DYNAMIC),
            (&mut p.kinematics, "Kinematisch", crate::physics_view::KINEMATIC),
            (&mut p.triggers, "Trigger", crate::physics_view::TRIGGER),
        ] {
            ui.horizontal(|ui| {
                ui.checkbox(on, format!("Kollisionsgeometrie {label}"));
                ui.label(RichText::new(icons::SQUARE).color(egui::Rgba::from_rgb(color[0], color[1], color[2])));
            });
        }
        ui.separator();
        ui.checkbox(&mut p.on_top, "Tiefentest deaktivieren").on_hover_text("Verdeckte Kollisionen durch alles hindurch zeigen.");
        // Etwas auszuwählen, ohne dass etwas erscheint, wäre verwirrend.
        sh.physics |= before.physics_parts != sh.physics_parts && all != Some(false);
        before != *sh
    }

    fn view_pick(&mut self, ui: &mut egui::Ui) -> bool {
        let p = &mut self.panels.viewport.view.pick;
        let mut changed = false;
        changed |= ui.checkbox(&mut p.lights, "Lichter").changed();
        changed |= ui.checkbox(&mut p.audio, "Audio Quelle").changed();
        changed |= ui.checkbox(&mut p.cameras, "Kameras").changed();
        changed |= ui.checkbox(&mut p.splines, "Splines").on_hover_text("Klick auf die Kurve wählt die Spline.").changed();
        changed |= ui.checkbox(&mut p.spline_cvs, "Spline-Kontrollpunkte").changed();
        changed |= ui.checkbox(&mut p.spline_eps, "Spline Edit Points").changed();
        changed |= ui.checkbox(&mut p.terrains, "Terrains").changed();
        changed |= ui.checkbox(&mut p.meshes, "Meshes").changed();
        changed |= ui.checkbox(&mut p.notes, "Notizen").changed();
        changed |= ui.checkbox(&mut p.non_renderable, "Nicht darstellbar").on_hover_text("nonRenderable-Shapes (z. B. Kollisionen) per Klick auswählbar.").changed();
        changed |= ui.checkbox(&mut p.bones, "Einzelne Gewichtsknoten").on_hover_text("Bone-Symbole im Viewport anklickbar.").changed();
        changed |= ui.checkbox(&mut p.terrain_decals, "Terrain-Decals").changed();
        if !(p.lights || p.audio || p.cameras) {
            // nichts weiter: Symbole bleiben sichtbar, sind aber nicht klickbar
        }
        changed
    }

    fn view_profile(&mut self, ui: &mut egui::Ui, torn: bool) -> bool {
        self.sync_config();
        let current = self.config.active_profile();
        if current == QualityProfile::Custom {
            ui.label(RichText::new("Aktuell: benutzerdefiniert").weak());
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
        tracing::info!("Qualitätsprofil: {}", p.label());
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
