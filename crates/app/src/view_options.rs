//! Optionen des Ansicht-Menüs (nach dem Vorbild des GIANTS Editors): Anzeigen/Auswählbar-Filter,
//! Qualitätsprofile und Kameramodi. Wird in der Konfiguration gespeichert.

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

/// Ansicht → Anzeigen. Standardwerte wie im GIANTS Editor 10, außer Terrain-Decals (hier an, damit die
/// Projektion wie bisher sichtbar bleibt).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowFlags {
    pub lights: bool,
    pub audio: bool,
    /// Bounding-Kugeln der ausgewählten Shapes („Form BVs“).
    pub bounding_volumes: bool,
    pub cameras: bool,
    /// Auswahl hervorheben.
    pub selected: bool,
    pub spline_cvs: bool,
    pub spline_eps: bool,
    pub notes: bool,
    pub terrain_wireframe: bool,
    pub terrain_decals: bool,
    /// Bones der Skins als Symbol mit Linie zum Eltern-Bone.
    pub bones: bool,
    /// Alle Navigationsmeshes, sonst nur die ausgewählten.
    pub nav_meshes: bool,
    /// Kollisionen nach `physics_parts` einblenden.
    pub physics: bool,
    pub physics_parts: PhysicsFlags,
}

/// Ansicht → Anzeigen → Physikalische Auswahl (Standard wie im GE 10.0.14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhysicsFlags {
    /// Achsen des Körpers.
    pub frames: bool,
    pub aabbs: bool,
    pub centers_of_mass: bool,
    pub statics: bool,
    pub dynamics: bool,
    pub kinematics: bool,
    pub triggers: bool,
    /// Durch alles hindurch zeigen.
    pub on_top: bool,
}

impl Default for PhysicsFlags {
    fn default() -> Self {
        Self { frames: false, aabbs: false, centers_of_mass: false, statics: true, dynamics: true, kinematics: true, triggers: false, on_top: false }
    }
}

impl Default for ShowFlags {
    fn default() -> Self {
        Self {
            lights: false,
            audio: false,
            bounding_volumes: false,
            cameras: true,
            selected: true,
            spline_cvs: true,
            spline_eps: true,
            notes: true,
            terrain_wireframe: false,
            terrain_decals: true,
            bones: true,
            nav_meshes: false,
            physics: false,
            physics_parts: PhysicsFlags::default(),
        }
    }
}

/// Ansicht → Auswählbar: welche Objektarten ein Klick im Viewport auswählen kann (Standard wie im GE, außer nonRenderable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PickFlags {
    pub lights: bool,
    pub audio: bool,
    pub cameras: bool,
    pub splines: bool,
    pub spline_cvs: bool,
    pub spline_eps: bool,
    pub terrains: bool,
    pub meshes: bool,
    pub notes: bool,
    /// `nonRenderable`-Shapes (z. B. Kollisionen); anders als im GE standardmäßig aus [Nutzer].
    /// Neuer Name in der Config, weil ältere Versionen den früheren Standard (an) gespeichert haben.
    #[serde(rename = "pick_non_renderable")]
    pub non_renderable: bool,
    pub terrain_decals: bool,
    /// Bone-Symbole (GE: „Einzelne Gewichtsknoten“).
    pub bones: bool,
}

impl Default for PickFlags {
    fn default() -> Self {
        Self {
            lights: true,
            audio: true,
            cameras: true,
            splines: true,
            spline_cvs: true,
            spline_eps: true,
            terrains: false,
            meshes: true,
            notes: true,
            non_renderable: false,
            terrain_decals: false,
            bones: true,
        }
    }
}

/// Ansicht-Optionen, die nicht direkt in `RenderSettings` liegen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewOptions {
    /// Rechte Maustaste dreht um den zuletzt gerahmten Punkt (F) statt um die Kamera.
    pub framed_rotate: bool,
    /// Egoperspektive: Kamera bleibt in Augenhöhe über dem Terrain.
    pub first_person: bool,
    /// Pixel-Lupe um den Mauszeiger.
    pub magnifier: bool,
    pub show: ShowFlags,
    pub pick: PickFlags,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self { framed_rotate: false, first_person: false, magnifier: false, show: ShowFlags::default(), pick: PickFlags::default() }
    }
}

/// Augenhöhe in der Egoperspektive (m über dem Terrain).
pub const EYE_HEIGHT: f32 = 1.8;
/// Lupe: Radius (Punkte) und Vergrößerung.
pub const MAGNIFIER_RADIUS: f32 = 90.0;
pub const MAGNIFIER_ZOOM: f32 = 8.0;

/// Ansicht → Profil. Setzt Schatten, Foliage-Sichtweite, Terrain-Detail und Texturgröße.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityProfile {
    /// Werte wurden einzeln in den Einstellungen gewählt.
    #[default]
    Custom,
    Auto,
    VeryLow,
    Low,
    Medium,
    High,
    VeryHigh,
    Ultra,
    XboxSeriesS,
    XboxSeriesX,
    PlayStation5,
    Switch2,
}

/// Werte eines Profils.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileValues {
    pub shadows: bool,
    pub shadow_resolution: u32,
    pub shadow_distance: f32,
    pub soft_shadows: bool,
    pub foliage_distance: f32,
    pub terrain_detail: f32,
    pub texture_max_size: u32,
}

impl QualityProfile {
    pub const ALL: [QualityProfile; 11] = [
        QualityProfile::Auto,
        QualityProfile::VeryLow,
        QualityProfile::Low,
        QualityProfile::Medium,
        QualityProfile::High,
        QualityProfile::VeryHigh,
        QualityProfile::Ultra,
        QualityProfile::XboxSeriesS,
        QualityProfile::XboxSeriesX,
        QualityProfile::PlayStation5,
        QualityProfile::Switch2,
    ];

    pub fn label(self) -> &'static str {
        match self {
            QualityProfile::Custom => t!("Custom##profile"),
            QualityProfile::Auto => t!("Auto"),
            QualityProfile::VeryLow => t!("Very low"),
            QualityProfile::Low => t!("Low"),
            QualityProfile::Medium => t!("Medium"),
            QualityProfile::High => t!("High"),
            QualityProfile::VeryHigh => t!("Very high"),
            QualityProfile::Ultra => t!("Ultra"),
            QualityProfile::XboxSeriesS => t!("Xbox Series S"),
            QualityProfile::XboxSeriesX => t!("Xbox Series X"),
            QualityProfile::PlayStation5 => t!("PlayStation 5"),
            QualityProfile::Switch2 => t!("Switch 2"),
        }
    }

    /// Konsolen sind eigene Einträge im GE; hier auf die nächste PC-Stufe abgebildet [H].
    pub fn values(self) -> Option<ProfileValues> {
        let v = |shadows, shadow_resolution, shadow_distance, soft_shadows, foliage_distance, terrain_detail, texture_max_size| ProfileValues {
            shadows,
            shadow_resolution,
            shadow_distance,
            soft_shadows,
            foliage_distance,
            terrain_detail,
            texture_max_size,
        };
        Some(match self {
            QualityProfile::Custom => return None,
            QualityProfile::VeryLow => v(false, 1024, 200.0, false, 0.5, 1.0, 512),
            QualityProfile::Low | QualityProfile::Switch2 => v(true, 1024, 250.0, false, 0.7, 1.5, 1024),
            QualityProfile::Medium | QualityProfile::XboxSeriesS => v(true, 2048, 400.0, true, 0.85, 2.0, 2048),
            QualityProfile::Auto | QualityProfile::High | QualityProfile::XboxSeriesX | QualityProfile::PlayStation5 => {
                v(true, 2048, 600.0, true, 1.0, 2.0, 2048)
            }
            QualityProfile::VeryHigh => v(true, 4096, 800.0, true, 1.25, 2.5, 4096),
            QualityProfile::Ultra => v(true, 4096, 1000.0, true, 1.5, 3.0, 4096),
        })
    }

    /// Schreibt die Profilwerte in die Konfiguration.
    pub fn apply(self, config: &mut AppConfig) {
        config.quality_profile = self;
        let Some(v) = self.values() else { return };
        config.shadows = v.shadows;
        config.shadow_resolution = v.shadow_resolution;
        config.shadow_distance = v.shadow_distance;
        config.soft_shadows = v.soft_shadows;
        config.foliage_distance = v.foliage_distance;
        config.terrain_detail = v.terrain_detail;
        config.texture_max_size = v.texture_max_size;
    }
}

/// Werte der Konfiguration, die ein Profil setzt.
pub fn current_values(c: &AppConfig) -> ProfileValues {
    ProfileValues {
        shadows: c.shadows,
        shadow_resolution: c.shadow_resolution,
        shadow_distance: c.shadow_distance,
        soft_shadows: c.soft_shadows,
        foliage_distance: c.foliage_distance,
        terrain_detail: c.terrain_detail,
        texture_max_size: c.texture_max_size,
    }
}

impl AppConfig {
    /// Gewähltes Profil, solange seine Werte noch gelten; sonst `Custom`.
    pub fn active_profile(&self) -> QualityProfile {
        let p = self.quality_profile;
        if p.values() == Some(current_values(self)) { p } else { QualityProfile::Custom }
    }

    /// Budget des Texture Streamings in Bytes (`None` = aus).
    pub fn streaming_budget(&self) -> Option<u64> {
        self.texture_streaming.then(|| (self.texture_budget_mb as u64) << 20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_giants_editor() {
        let s = ShowFlags::default();
        assert!(s.cameras && s.selected && s.spline_cvs && s.spline_eps && s.notes);
        assert!(!s.lights && !s.audio && !s.bounding_volumes && !s.terrain_wireframe);
        let p = PickFlags::default();
        assert!(p.lights && p.audio && p.cameras && p.splines && p.meshes && p.notes);
        assert!(!p.terrains && !p.terrain_decals);
    }

    /// [Nutzer] Nicht darstellbare Shapes sind nicht anklickbar, auch wenn eine ältere Config den früheren
    /// Standard (an) gespeichert hat. Bewusst wieder eingeschaltet bleibt es gespeichert.
    #[test]
    fn non_renderable_shapes_are_not_pickable_by_default() {
        assert!(!PickFlags::default().non_renderable);
        let old: PickFlags = serde_json::from_str(r#"{"lights": false, "non_renderable": true}"#).unwrap();
        assert!(!old.lights && !old.non_renderable);
        let on = PickFlags { non_renderable: true, ..PickFlags::default() };
        let saved = serde_json::to_string(&on).unwrap();
        assert_eq!(serde_json::from_str::<PickFlags>(&saved).unwrap(), on);
    }

    #[test]
    fn profiles_write_all_quality_values() {
        let mut c = AppConfig::default();
        QualityProfile::VeryLow.apply(&mut c);
        assert_eq!(c.quality_profile, QualityProfile::VeryLow);
        assert!(!c.shadows);
        assert_eq!(c.texture_max_size, 512);
        QualityProfile::Ultra.apply(&mut c);
        assert!(c.shadows && c.soft_shadows);
        assert_eq!((c.shadow_resolution, c.texture_max_size), (4096, 4096));
        assert!(c.foliage_distance > 1.0 && c.terrain_detail > 2.0);
        // Profile sind monoton: höhere Stufe = mindestens gleiche Schattendistanz
        let order = [QualityProfile::VeryLow, QualityProfile::Low, QualityProfile::Medium, QualityProfile::High, QualityProfile::VeryHigh, QualityProfile::Ultra];
        for w in order.windows(2) {
            let (a, b) = (w[0].values().unwrap(), w[1].values().unwrap());
            assert!(a.shadow_distance <= b.shadow_distance, "{:?}", w);
            assert!(a.texture_max_size <= b.texture_max_size, "{:?}", w);
        }
        assert_eq!(c.active_profile(), QualityProfile::Ultra);
        c.shadow_distance = 123.0;
        assert_eq!(c.active_profile(), QualityProfile::Custom, "manuell geändert");
        assert_eq!(AppConfig::default().active_profile(), QualityProfile::Custom);
    }
}
