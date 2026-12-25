//! Terrain-Pinsel im Viewport (Fenster „Terrain Brushes“, Reiter Höhe/Textur/Foliage/Info/Mesh).
//!
//! Bedienung wie im GE: linke/mittlere/rechte Maustaste haben je eine Operation (LMT/MMT/RMT), gedrückte Alt-Taste
//! oder „Kamera“ als Operation überlässt die Taste der Kamera. Strg+R übernimmt den Wert unter dem Pinsel
//! (Höhe, Textur, Foliage mit Wachstumszustand, Info-Wert), Strg+Mausrad ändert die Größe. Ein Strich ist ein
//! Undo-Schritt. Die Operationen liegen in [`scene::brush`], das Fenster in [`crate::panels::terrain_brush`].

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Color32, Pos2, Stroke};
use render::glam::{Mat4, Quat, Vec2, Vec3};
use scene::brush::{self as sb, BitsMatch, PaintFilter, PaintOp, PlaneCondition, PlanePaint};
use scene::{Command as SceneCommand, NodeId, PlaneKind};
use serde::{Deserialize, Serialize};

use crate::gizmo::View;
use crate::keybinds::{Command, Keybinds};
use crate::panels::OpenMap;

/// Reiter des Pinsel-Fensters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BrushTab {
    #[default]
    Height,
    Texture,
    Foliage,
    Info,
    Mesh,
    /// Eigenes Fenster „Prozedurale Platzierung“ ([`crate::procedural`]).
    Placement,
}

impl BrushTab {
    /// Reiter im Fenster „Terrain Brushes“.
    pub const ALL: [BrushTab; 5] = [BrushTab::Height, BrushTab::Texture, BrushTab::Foliage, BrushTab::Info, BrushTab::Mesh];

    pub fn label(self) -> &'static str {
        match self {
            BrushTab::Height => "Höhe",
            BrushTab::Texture => "Textur",
            BrushTab::Foliage => "Foliage",
            BrushTab::Info => "Info",
            BrushTab::Mesh => "Mesh",
            BrushTab::Placement => "Prozedurale Platzierung",
        }
    }

    /// Fenster, zu dem der Pinsel gehört; ohne dieses Fenster malt er nicht.
    pub fn window(self) -> crate::workspace::Tab {
        match self {
            BrushTab::Placement => crate::workspace::Tab::Placement,
            _ => crate::workspace::Tab::TerrainBrushes,
        }
    }

    /// Der Reiter bietet (und beachtet) das Rauschen.
    pub fn has_noise(self) -> bool {
        matches!(self, BrushTab::Height | BrushTab::Texture | BrushTab::Foliage)
    }

    /// Bezeichnung des Undo-Schritts.
    fn stroke_label(self) -> &'static str {
        match self {
            BrushTab::Height => "Terrain formen",
            BrushTab::Texture => "Textur malen",
            BrushTab::Foliage => "Foliage malen",
            BrushTab::Info => "Info-Layer malen",
            BrushTab::Mesh => "Meshes malen",
            BrushTab::Placement => "Prozedurale Platzierung",
        }
    }
}

/// Operation einer Maustaste.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonOp {
    /// Taste bleibt bei der Kamera.
    Camera,
    Add,
    Remove,
    Smooth,
    Replace,
    Erode,
}

impl ButtonOp {
    pub fn label(self) -> &'static str {
        match self {
            ButtonOp::Camera => "Kamera",
            ButtonOp::Add => "Hinzufügen",
            ButtonOp::Remove => "Entfernen",
            ButtonOp::Smooth => "Glätten",
            ButtonOp::Replace => "Ersetzen",
            ButtonOp::Erode => "Erodieren",
        }
    }

    pub fn options(tab: BrushTab) -> &'static [ButtonOp] {
        match tab {
            BrushTab::Height => &[ButtonOp::Add, ButtonOp::Remove, ButtonOp::Smooth, ButtonOp::Replace, ButtonOp::Erode, ButtonOp::Camera],
            _ => &[ButtonOp::Add, ButtonOp::Remove, ButtonOp::Camera],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PenShape {
    #[default]
    Round,
    Square,
}

impl PenShape {
    pub fn label(self) -> &'static str {
        match self {
            PenShape::Round => "Rund",
            PenShape::Square => "Quadratisch",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitCfg {
    #[default]
    None,
    OnlyRaise,
    OnlyLower,
}

impl LimitCfg {
    pub const ALL: [LimitCfg; 3] = [LimitCfg::None, LimitCfg::OnlyRaise, LimitCfg::OnlyLower];
    pub fn label(self) -> &'static str {
        match self {
            LimitCfg::None => "Kein",
            LimitCfg::OnlyRaise => "Nur anheben",
            LimitCfg::OnlyLower => "Nur absenken",
        }
    }
    fn scene(self) -> sb::ReplaceLimit {
        match self {
            LimitCfg::None => sb::ReplaceLimit::None,
            LimitCfg::OnlyRaise => sb::ReplaceLimit::OnlyRaise,
            LimitCfg::OnlyLower => sb::ReplaceLimit::OnlyLower,
        }
    }
}

/// GE „Rauschen“.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseSettings {
    pub enabled: bool,
    /// Nur auf Hinzufügen/Ersetzen wirken.
    pub only_add: bool,
    pub seed: u32,
    pub persistence: f32,
    /// 1/m.
    pub frequency: f32,
    pub octaves: u32,
}

impl Default for NoiseSettings {
    fn default() -> Self {
        Self { enabled: false, only_add: false, seed: 0, persistence: 0.6, frequency: 0.25, octaves: 5 }
    }
}

/// Pinselspitze: gilt für alle Reiter gemeinsam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PenSettings {
    /// Radius in m.
    pub size: f32,
    pub hardness: f32,
    pub shape: PenShape,
}

impl Default for PenSettings {
    fn default() -> Self {
        Self { size: 8.0, hardness: 0.5, shape: PenShape::Round }
    }
}

/// Maustasten, Deckkraft und Rauschen: einmal für die Höhe, einmal für alle anderen Reiter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrushSettings {
    /// LMT, MMT, RMT.
    pub buttons: [ButtonOp; 3],
    /// Deckkraft je Taste – nur die Höhe kennt sie, sonst wird immer voll gemalt ([`Self::opacity_for`]).
    pub opacity: [f32; 3],
    pub noise: NoiseSettings,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self::for_tab(BrushTab::Height)
    }
}

impl BrushSettings {
    pub fn for_tab(tab: BrushTab) -> Self {
        match tab {
            BrushTab::Height => Self {
                buttons: [ButtonOp::Add, ButtonOp::Smooth, ButtonOp::Remove],
                opacity: [0.3, 1.0, 0.3],
                noise: NoiseSettings::default(),
            },
            _ => Self {
                buttons: [ButtonOp::Add, ButtonOp::Camera, ButtonOp::Remove],
                opacity: [1.0; 3],
                noise: NoiseSettings { frequency: 0.1, ..Default::default() },
            },
        }
    }

    /// Deckkraft für Taste `button` (nur die Höhe hat eine einstellbare).
    pub fn opacity_for(&self, tab: BrushTab, button: usize) -> f32 {
        if tab == BrushTab::Height { self.opacity[button] } else { 1.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ErosionCfg {
    pub drops: u32,
    pub lifetime: u32,
    pub erosion: f32,
    pub deposition: f32,
    pub inertia: f32,
    pub evaporation: f32,
}

impl Default for ErosionCfg {
    fn default() -> Self {
        let e = sb::Erosion::default();
        Self { drops: e.drops, lifetime: e.lifetime, erosion: e.erosion, deposition: e.deposition, inertia: e.inertia, evaporation: e.evaporation }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeightOptions {
    /// Zielhöhe für „Ersetzen“ (Welt-m, Strg+R übernimmt).
    pub replace_height: f32,
    pub replace_limit: LimitCfg,
    pub erosion: ErosionCfg,
}

/// GE „Limit-To“.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitOptions {
    pub enabled: bool,
    /// Textur-Layer oder CombinedLayer (leer = egal).
    pub texture: String,
    /// FoliageType (leer = egal).
    pub foliage: String,
    /// Zustand der Foliage (0 = beliebig).
    pub foliage_state: u32,
    /// Neigung (Grad).
    pub slope_start: f32,
    pub slope_end: f32,
}

impl Default for LimitOptions {
    fn default() -> Self {
        Self { enabled: false, texture: String::new(), foliage: String::new(), foliage_state: 0, slope_start: 0.0, slope_end: 90.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextureOptions {
    /// CombinedLayer oder Layer.
    pub layer: String,
    pub limit: LimitOptions,
}

/// Was „Entfernen“ im Foliage-Reiter löscht.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FoliageRemove {
    /// Alles im FoliageMultiLayer der gewählten Foliage (alle Früchte dieser Density Map).
    #[default]
    MultiLayer,
    /// Nur die gewählte Foliage, in jedem Zustand.
    Type,
    /// Nur die gewählte Foliage im gewählten Zustand.
    TypeAndState,
}

impl FoliageRemove {
    pub const ALL: [FoliageRemove; 3] = [FoliageRemove::MultiLayer, FoliageRemove::Type, FoliageRemove::TypeAndState];
    pub fn label(self) -> &'static str {
        match self {
            FoliageRemove::MultiLayer => "Alles im MultiLayer",
            FoliageRemove::Type => "Nur diese Foliage",
            FoliageRemove::TypeAndState => "Nur Foliage + Status",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            FoliageRemove::MultiLayer => "Löscht alle Früchte/Pflanzen, die mit der gewählten Ebene im selben MultiLayer liegen",
            FoliageRemove::Type => "Löscht nur die gewählte Ebene, egal in welchem Wachstumszustand",
            FoliageRemove::TypeAndState => "Löscht nur die gewählte Ebene im gewählten Status",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoliageOptions {
    /// FoliageType.
    pub foliage: String,
    /// Wachstumszustand (1 = erster Zustand der Foliage-XML).
    pub state: u32,
    pub remove: FoliageRemove,
    pub limit: LimitOptions,
}

impl Default for FoliageOptions {
    fn default() -> Self {
        Self { foliage: String::new(), state: 1, remove: FoliageRemove::default(), limit: LimitOptions::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InfoOptions {
    pub layer: String,
    /// Kanalgruppe; leer oder im Layer unbekannt = erste Gruppe des Layers ([`info_group`]).
    pub group: String,
    pub value: u32,
    /// „Entfernen“ löscht jeden Wert (sonst nur den gewählten).
    pub remove_any: bool,
    /// Werte im Viewport einfärben.
    pub show: bool,
}

impl Default for InfoOptions {
    fn default() -> Self {
        Self { layer: String::new(), group: String::new(), value: 1, remove_any: false, show: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshOptions {
    /// Abstand zu anderen Objekten der Zielgruppe (m), je Objekt zufällig zwischen min und max.
    pub min_dist: f32,
    pub max_dist: f32,
    pub slope_start: f32,
    pub slope_end: f32,
    pub scale_min: f32,
    pub scale_max: f32,
    pub align_to_terrain: bool,
    pub random_y: bool,
    /// Name der TransformGroup, unter die gemalt wird (wird bei Bedarf angelegt).
    pub target: String,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self { min_dist: 9.0, max_dist: 16.0, slope_start: 0.0, slope_end: 90.0, scale_min: 0.9, scale_max: 1.2, align_to_terrain: false, random_y: true, target: "meshBrush".into() }
    }
}

/// Voreinstellung: die Pinselspitze gilt in jedem Reiter, Tasten/Deckkraft/Rauschen nur in der Art von Reiter
/// (Höhe bzw. Malen), in der sie gespeichert wurde.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrushPreset {
    pub name: String,
    pub tab: BrushTab,
    pub pen: PenSettings,
    pub brush: BrushSettings,
}

/// Persistente Einstellungen aller Reiter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrushConfig {
    pub tab: BrushTab,
    pub pen: PenSettings,
    pub height: BrushSettings,
    /// Textur, Foliage, Info und Mesh.
    pub paint: BrushSettings,
    pub height_opts: HeightOptions,
    pub texture_opts: TextureOptions,
    pub foliage_opts: FoliageOptions,
    pub info_opts: InfoOptions,
    pub mesh_opts: MeshOptions,
    pub presets: Vec<BrushPreset>,
    pub procedural: crate::procedural::ProceduralConfig,
}

impl Default for BrushConfig {
    fn default() -> Self {
        Self {
            tab: BrushTab::Height,
            pen: PenSettings::default(),
            height: BrushSettings::for_tab(BrushTab::Height),
            paint: BrushSettings::for_tab(BrushTab::Texture),
            height_opts: HeightOptions::default(),
            texture_opts: TextureOptions::default(),
            foliage_opts: FoliageOptions::default(),
            info_opts: InfoOptions::default(),
            mesh_opts: MeshOptions::default(),
            presets: Vec::new(),
            procedural: Default::default(),
        }
    }
}

impl BrushConfig {
    pub fn brush(&self, tab: BrushTab) -> &BrushSettings {
        match tab {
            BrushTab::Height => &self.height,
            _ => &self.paint,
        }
    }

    pub fn brush_mut(&mut self, tab: BrushTab) -> &mut BrushSettings {
        match tab {
            BrushTab::Height => &mut self.height,
            _ => &mut self.paint,
        }
    }

    /// Aktuelle Einstellungen des Reiters `tab` als Voreinstellung.
    pub fn preset(&self, name: &str, tab: BrushTab) -> BrushPreset {
        BrushPreset { name: name.to_string(), tab, pen: self.pen.clone(), brush: self.brush(tab).clone() }
    }

    /// Voreinstellung `name` im Reiter `tab` anwenden.
    pub fn load_preset(&mut self, name: &str, tab: BrushTab) {
        let Some(p) = self.presets.iter().find(|p| p.name == name).cloned() else { return };
        self.pen = p.pen;
        if (p.tab == BrushTab::Height) == (tab == BrushTab::Height) {
            *self.brush_mut(tab) = p.brush;
        }
    }
}

/// Laufender Strich.
struct ActiveStroke {
    button: usize,
    tab: BrushTab,
    last: Vec2,
    last_time: f64,
    /// Fehler schon gemeldet (nicht jedes Bild).
    reported: bool,
    /// Mesh: Positionen der Objekte in der Zielgruppe und deren Mindestabstand.
    placed: Vec<(Vec2, f32)>,
    target: Option<NodeId>,
}

/// Laufzeitzustand (Teil des Viewport-Zustands).
#[derive(Default)]
pub struct BrushState {
    pub cfg: BrushConfig,
    /// Fenster offen (setzt die App aus dem Layout).
    pub window_open: bool,
    /// Malmodus aktiv (Werkzeugleiste oder Schalter im Fenster).
    pub active: bool,
    /// Terrainpunkt unter dem Mauszeiger.
    pub hover: Option<Vec3>,
    stroke: Option<ActiveStroke>,
    dabs: u32,
    /// Einstellungen geändert → Konfiguration speichern.
    pub changed: bool,
    pub message: crate::panels::widgets::Message,
    /// Mesh: Vorlagen (aus der Auswahl übernommen).
    pub mesh_templates: Vec<NodeId>,
    /// Zustandsnamen je FoliageType (aus den Foliage-XMLs).
    state_names: HashMap<String, Vec<String>>,
    /// Fenster: gewählte Voreinstellung, Name einer neuen.
    pub preset_sel: String,
    pub preset_new: Option<String>,
    /// Info-Layer (fileId), der sich nicht laden ließ – nicht in jedem Bild erneut versuchen.
    info_failed: Option<u32>,
    pub procedural: crate::procedural::ProceduralState,
}

/// Was die Maustasten im Malmodus tun (für die Kameranavigation): `true` = Taste gehört dem Pinsel.
pub type ButtonMask = [bool; 3];

const BUTTONS: [egui::PointerButton; 3] = [egui::PointerButton::Primary, egui::PointerButton::Middle, egui::PointerButton::Secondary];

impl BrushState {
    pub fn with_config(cfg: BrushConfig) -> Self {
        Self { cfg, ..Default::default() }
    }

    /// Malmodus wirkt (Fenster offen und aktiv).
    pub fn painting(&self) -> bool {
        self.active && self.window_open
    }

    pub fn in_stroke(&self) -> bool {
        self.stroke.is_some()
    }

    /// Aktiviert einen Reiter (Werkzeugleiste): gleicher Reiter erneut = aus.
    pub fn toggle_tab(&mut self, tab: BrushTab) {
        if self.active && self.cfg.tab == tab {
            self.active = false;
        } else {
            self.active = true;
            self.cfg.tab = tab;
        }
        self.changed = true;
    }

    /// Tasten, die gerade dem Pinsel gehören (Alt = alle der Kamera).
    pub fn buttons(&self, alt: bool, has_map: bool) -> ButtonMask {
        if !self.painting() || alt || !has_map {
            return [false; 3];
        }
        let b = self.cfg.brush(self.cfg.tab);
        b.buttons.map(|op| op != ButtonOp::Camera)
    }

    /// Vor der Kameranavigation: Strg+Mausrad ändert die Pinselgröße (Ereignisse werden entfernt).
    pub fn pre_input(&mut self, ui: &egui::Ui, hovered: bool) {
        if !self.painting() || !hovered {
            return;
        }
        let notches = ui.ctx().input_mut(|i| {
            let mut n = 0.0;
            i.events.retain(|e| match e {
                egui::Event::MouseWheel { delta, modifiers, unit, .. } if modifiers.command => {
                    n += match unit {
                        egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => delta.y.signum(),
                        egui::MouseWheelUnit::Point => delta.y / 50.0,
                    };
                    false
                }
                _ => true,
            });
            n
        });
        if notches != 0.0 {
            let pen = &mut self.cfg.pen;
            pen.size = (pen.size * 1.12f32.powf(notches)).clamp(0.25, 500.0);
            self.changed = true;
        }
    }

    /// Eingaben im Malmodus. `true` = Viewport-Klicks gehören dem Pinsel (kein Picking/Gizmo).
    pub fn input(&mut self, ui: &egui::Ui, o: &mut OpenMap, view: &View, resp: &egui::Response, keys: Option<&Keybinds>) -> bool {
        if !self.painting() {
            self.finish(o);
            return false;
        }
        self.hover = match (resp.hover_pos().or_else(|| ui.input(|i| i.pointer.latest_pos())), o.terrain.as_deref()) {
            (Some(p), Some(t)) if resp.hovered() || self.stroke.is_some() => crate::field_overlay::ray_terrain(t, &view.ray(Vec2::new(p.x, p.y))),
            _ => None,
        };
        if let Some(k) = keys {
            if k.take(ui.ctx(), Command::BrushPick) {
                self.pick(o);
            }
        }
        let (now, alt, down, pressed) = ui.input(|i| {
            (i.time, i.modifiers.alt, BUTTONS.map(|b| i.pointer.button_down(b)), BUTTONS.map(|b| i.pointer.button_pressed(b)))
        });
        // Strich extern beendet (Strg+Z, Speichern während des Malens) oder Alt gedrückt → nicht weitermalen;
        // ein neuer Strich beginnt erst mit dem nächsten Drücken.
        if self.stroke.is_some() && (!o.map.in_stroke() || alt) {
            self.finish(o);
        }
        let tab = self.cfg.tab;
        if self.stroke.is_none() && !alt && resp.hovered() {
            let b = self.cfg.brush(tab);
            if let Some(button) = (0..3).find(|&k| pressed[k] && b.buttons[k] != ButtonOp::Camera) {
                if let Some(h) = self.hover {
                    let p = Vec2::new(h.x, h.z);
                    let label = match tab {
                        BrushTab::Placement => crate::procedural::ProceduralState::stroke_label(self.cfg.procedural.mode),
                        _ => tab.stroke_label(),
                    };
                    o.map.begin_stroke(label);
                    self.procedural.begin();
                    let mut s = ActiveStroke { button, tab, last: p, last_time: now, reported: false, placed: Vec::new(), target: None };
                    if tab == BrushTab::Mesh {
                        self.mesh_begin(o, &mut s);
                    }
                    self.stroke = Some(s);
                    // erster Abdruck sofort
                    self.apply(o, p, p, 1.0 / 30.0);
                }
            }
        }
        if let Some(s) = &self.stroke {
            if !down[s.button] || s.tab != tab {
                self.finish(o);
            } else if let Some(h) = self.hover {
                let p = Vec2::new(h.x, h.z);
                let dt = (now - s.last_time).clamp(0.0, 0.1) as f32;
                let from = s.last;
                if dt > 0.0 {
                    self.apply(o, from, p, dt);
                }
                if let Some(s) = &mut self.stroke {
                    s.last = p;
                    s.last_time = now;
                }
            }
            ui.ctx().request_repaint();
        }
        if self.hover.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        resp.hovered() || self.stroke.is_some()
    }

    /// Strich abschließen (ein Undo-Schritt).
    pub fn finish(&mut self, o: &mut OpenMap) {
        if let Some(s) = self.stroke.take() {
            o.map.end_stroke();
            // Eine Fehlermeldung des Strichs bleibt stehen.
            if let (BrushTab::Placement, false, Some(result)) = (s.tab, s.reported, self.procedural.end()) {
                self.message.0 = Some(result);
            }
        }
    }

    /// Abdrücke von `from` nach `to` (Abstand ≤ ¼ Radius), zusammen `dt` Sekunden.
    fn apply(&mut self, o: &mut OpenMap, from: Vec2, to: Vec2, dt: f32) {
        let Some(s) = &self.stroke else { return };
        let (tab, button) = (s.tab, s.button);
        let b = self.cfg.brush(tab).clone();
        let pen = self.cfg.pen.clone();
        let spacing = (pen.size * 0.25).max(0.1);
        // Die Platzierung rechnet den ganzen Zug auf einmal.
        let n = if tab == BrushTab::Placement { 1.0 } else { (to - from).length() / spacing }.ceil().max(1.0) as usize;
        let op = b.buttons[button];
        for k in 1..=n {
            let c = if n == 1 { to } else { from.lerp(to, k as f32 / n as f32) };
            self.dabs = self.dabs.wrapping_add(1);
            let dab = sb::Dab {
                brush: sb::Brush {
                    center: c,
                    radius: pen.size.max(0.05),
                    hardness: pen.hardness,
                    opacity: b.opacity_for(tab, button),
                    shape: match pen.shape {
                        PenShape::Round => sb::BrushShape::Round,
                        PenShape::Square => sb::BrushShape::Square,
                    },
                },
                dt: dt / n as f32,
                seed: self.dabs.wrapping_mul(0x9e37_79b9),
                noise: (b.noise.enabled && tab.has_noise()).then_some(sb::Noise {
                    params: sb::NoiseParams { seed: b.noise.seed, persistence: b.noise.persistence, frequency: b.noise.frequency, octaves: b.noise.octaves },
                    only_add: b.noise.only_add,
                }),
            };
            let r = match tab {
                BrushTab::Placement => self.procedural.dab(&self.cfg.procedural, o, dab.brush, from, to, op != ButtonOp::Remove),
                _ => self.dab(o, tab, op, &dab),
            };
            if let Err(e) = r {
                let s = self.stroke.as_mut().expect("Strich");
                if !s.reported {
                    s.reported = true;
                    tracing::error!("{}: {e}", tab.stroke_label());
                    self.message.0 = Some((false, e));
                }
                return;
            }
        }
    }

    fn dab(&mut self, o: &mut OpenMap, tab: BrushTab, op: ButtonOp, dab: &sb::Dab) -> Result<(), String> {
        let add = op != ButtonOp::Remove;
        let paint_op = if add { PaintOp::Add } else { PaintOp::Remove };
        let err = |e: scene::SceneError| e.to_string();
        match tab {
            BrushTab::Height => {
                let h = &self.cfg.height_opts;
                let e = &h.erosion;
                let hop = match op {
                    ButtonOp::Add => sb::HeightOp::Raise,
                    ButtonOp::Remove => sb::HeightOp::Lower,
                    ButtonOp::Smooth => sb::HeightOp::Smooth,
                    ButtonOp::Replace => sb::HeightOp::Replace { height: h.replace_height, limit: h.replace_limit.scene() },
                    ButtonOp::Erode => sb::HeightOp::Erode(sb::Erosion {
                        drops: e.drops,
                        lifetime: e.lifetime,
                        erosion: e.erosion,
                        deposition: e.deposition,
                        inertia: e.inertia,
                        evaporation: e.evaporation,
                    }),
                    ButtonOp::Camera => return Ok(()),
                };
                o.map.brush_heights(dab, &hop).map(|_| ()).map_err(err)
            }
            BrushTab::Texture => {
                let layers = texture_targets(o, &self.cfg.texture_opts.layer);
                if layers.is_empty() {
                    return Err("keine Textur gewählt".into());
                }
                let filter = self.filter(o, &self.cfg.texture_opts.limit.clone());
                o.map.brush_texture(dab, &layers, paint_op, &filter).map(|_| ()).map_err(err)
            }
            BrushTab::Foliage => {
                let f = &self.cfg.foliage_opts;
                let Some(t) = foliage_target(&o.map, &f.foliage) else { return Err("keine Foliage gewählt".into()) };
                let value = t.value(f.state.max(1));
                let remove_where = match f.remove {
                    FoliageRemove::MultiLayer => None,
                    // ohne Typ-Kanäle enthält die Density Map nur diese Foliage
                    FoliageRemove::Type => (t.type_bits > 0).then_some(BitsMatch { first: 0, num: t.type_bits, value: t.type_index }),
                    FoliageRemove::TypeAndState => Some(BitsMatch { first: 0, num: t.num_channels, value }),
                };
                let paint = PlanePaint { file_id: t.file_id, first: 0, num: t.num_channels, value, remove_where };
                let filter = self.filter(o, &self.cfg.foliage_opts.limit.clone());
                o.map.brush_plane(dab, &paint, paint_op, &filter).map(|_| ()).map_err(err)
            }
            BrushTab::Info => {
                let i = &self.cfg.info_opts;
                let Some((file_id, first, num)) = info_target(&o.map, &i.layer, &i.group) else { return Err("kein Info-Layer gewählt".into()) };
                let value = i.value.min(terrain::grid::bit_mask(num));
                let paint = PlanePaint { file_id, first, num, value, remove_where: (!i.remove_any).then_some(BitsMatch { first, num, value }) };
                o.map.brush_plane(dab, &paint, paint_op, &PaintFilter::default()).map(|_| ()).map_err(err)
            }
            BrushTab::Mesh => self.mesh_dab(o, dab, add),
            BrushTab::Placement => unreachable!("rechnet ganze Züge, siehe apply"),
        }
    }

    /// GE „Limit-To“ → Filter der Szene.
    fn filter(&self, o: &OpenMap, l: &LimitOptions) -> PaintFilter {
        if !l.enabled {
            return PaintFilter::default();
        }
        let slope = (l.slope_start > 0.0 || l.slope_end < 90.0).then_some((l.slope_start, l.slope_end));
        let on_layers = (!l.texture.is_empty()).then(|| texture_targets(o, &l.texture));
        let plane = foliage_target(&o.map, &l.foliage).map(|t| {
            let mut bits = Vec::new();
            if t.type_bits > 0 {
                bits.push(BitsMatch { first: 0, num: t.type_bits, value: t.type_index });
            }
            if l.foliage_state > 0 {
                bits.push(BitsMatch { first: t.type_bits, num: t.num_channels - t.type_bits, value: l.foliage_state });
            }
            PlaneCondition { file_id: t.file_id, bits, nonzero: true }
        });
        PaintFilter { slope, on_layers, plane }
    }

    /// Strg+R: Wert unter dem Pinsel übernehmen.
    fn pick(&mut self, o: &mut OpenMap) {
        let Some(h) = self.hover else { return };
        let (x, z) = (h.x, h.z);
        let msg = match self.cfg.tab {
            BrushTab::Height => o.map.terrain_height_at(x, z).map(|y| {
                self.cfg.height_opts.replace_height = (y * 100.0).round() / 100.0;
                format!("Höhe {:.2} m übernommen", self.cfg.height_opts.replace_height)
            }),
            BrushTab::Texture => o.map.texture_layer_at(x, z).and_then(|l| {
                let layers = o.terrain_tex.layers.as_ref()?;
                let name = &layers.layers.get(l)?.name;
                let pick = layers.combined.iter().find(|c| c.layers.iter().any(|n| n == name)).map_or(name.clone(), |c| c.name.clone());
                self.cfg.texture_opts.layer = pick.clone();
                Some(format!("Textur „{pick}“ übernommen"))
            }),
            BrushTab::Foliage => {
                let mut found = None;
                for d in o.map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage) {
                    let Ok(Some(v)) = o.map.plane_value_at(d.file_id, x, z) else { continue };
                    if v == 0 {
                        continue;
                    }
                    let tb = d.type_index_channels;
                    let (t, s) = if tb > 0 { (v & terrain::grid::bit_mask(tb), v >> tb) } else { (1, v) };
                    if let Some(name) = d.foliage_types.get(t.saturating_sub(1) as usize) {
                        found = Some((name.clone(), s));
                        break;
                    }
                }
                found.map(|(name, s)| {
                    let state = self.state_name(o, &name, s);
                    self.cfg.foliage_opts.foliage = name.clone();
                    self.cfg.foliage_opts.state = s.max(1);
                    format!("Foliage „{name}“, Zustand {s}{} übernommen", state.map_or(String::new(), |n| format!(" ({n})")))
                })
            }
            BrushTab::Info => {
                let i = self.cfg.info_opts.clone();
                info_target(&o.map, &i.layer, &i.group).and_then(|(fid, first, num)| {
                    let v = o.map.plane_value_at(fid, x, z).ok()??;
                    let v = (v >> first) & terrain::grid::bit_mask(num);
                    self.cfg.info_opts.value = v;
                    Some(format!("Info-Wert {v} übernommen"))
                })
            }
            BrushTab::Mesh => {
                let sel: Vec<NodeId> = o.map.top_level(o.map.selection.nodes());
                (!sel.is_empty()).then(|| {
                    self.mesh_templates = sel;
                    format!("{} Vorlage(n) aus der Auswahl übernommen", self.mesh_templates.len())
                })
            }
            BrushTab::Placement => None,
        };
        match msg {
            Some(m) => {
                tracing::info!("Pinsel: {m}");
                self.message.0 = Some((true, m));
                self.changed = true;
            }
            None => self.message.0 = Some((false, "Strg+R: unter dem Pinsel nichts zum Übernehmen".into())),
        }
    }

    /// Name des Zustands `state` (1-basiert) eines FoliageTypes (Foliage-XML, gecacht).
    pub fn state_name(&mut self, o: &OpenMap, foliage: &str, state: u32) -> Option<String> {
        self.state_names(o, foliage).get(state.checked_sub(1)? as usize).cloned()
    }

    /// Zustandsnamen eines FoliageTypes.
    pub fn state_names(&mut self, o: &OpenMap, foliage: &str) -> &[String] {
        if !self.state_names.contains_key(foliage) {
            let names = o
                .map
                .foliage_system()
                .and_then(|fs| fs.multi_layers.into_iter().flat_map(|m| m.types).find(|t| t.name == foliage))
                .and_then(|t| t.xml)
                .and_then(|p| render::assets::foliage_xml::FoliageXml::load(&p).ok())
                .and_then(|x| x.layers.into_iter().next())
                .map(|l| l.states.into_iter().map(|s| s.name).collect())
                .unwrap_or_default();
            self.state_names.insert(foliage.to_string(), names);
        }
        &self.state_names[foliage]
    }

    /// Neue Map: Strich und Caches verwerfen.
    pub fn reset(&mut self) {
        self.stroke = None;
        self.hover = None;
        self.mesh_templates.clear();
        self.state_names.clear();
        self.message.0 = None;
        self.info_failed = None;
        self.procedural.reset();
    }

    /// Der gewählte Info-Layer wird im Viewport eingefärbt.
    fn shows_info(&self) -> bool {
        self.window_open && self.cfg.tab == BrushTab::Info && self.cfg.info_opts.show
    }

    /// Vor dem Zeichnen: den angezeigten Info-Layer laden, damit er sofort nach dem Auswählen sichtbar ist.
    pub fn prepare(&mut self, o: &mut OpenMap) {
        if self.window_open && self.cfg.tab == BrushTab::Placement {
            if let Err(e) = self.procedural.prepare(&self.cfg.procedural, &mut o.map) {
                self.message.fail(e);
            }
        }
        if !self.shows_info() {
            return;
        }
        let i = &self.cfg.info_opts;
        let Some((file_id, ..)) = info_target(&o.map, &i.layer, &i.group) else { return };
        if o.map.plane(file_id).is_some() || self.info_failed == Some(file_id) {
            return;
        }
        if let Err(e) = o.map.load_plane(file_id) {
            tracing::error!("Info-Layer „{}“ laden: {e}", i.layer);
            self.message.0 = Some((false, format!("Info-Layer „{}“ lässt sich nicht laden: {e}", i.layer)));
            self.info_failed = Some(file_id);
        }
    }

    // ------------------------------------------------------------------ Mesh

    fn mesh_begin(&mut self, o: &mut OpenMap, s: &mut ActiveStroke) {
        let name = self.cfg.mesh_opts.target.trim().to_string();
        let name = if name.is_empty() { "meshBrush".to_string() } else { name };
        let target = o.map.find_by_name(&name);
        s.target = target;
        if let Some(t) = target {
            let (lo, hi) = (self.cfg.mesh_opts.min_dist, self.cfg.mesh_opts.max_dist.max(self.cfg.mesh_opts.min_dist));
            s.placed = o
                .map
                .children(t)
                .into_iter()
                .filter_map(|c| o.map.world_matrix(c))
                .map(|m| (Vec2::new(m.w_axis.x, m.w_axis.z), (lo + hi) * 0.5))
                .collect();
        }
    }

    fn mesh_dab(&mut self, o: &mut OpenMap, dab: &sb::Dab, add: bool) -> Result<(), String> {
        let m = self.cfg.mesh_opts.clone();
        let s = self.stroke.as_mut().expect("Strich");
        let b = dab.brush;
        if !add {
            let Some(t) = s.target else { return Ok(()) };
            // Kopien liegen genau an ihrem gemerkten Platz (Zentimeter)
            let place = |p: Vec2| (p * 100.0).round().as_ivec2();
            let mut removed = HashSet::new();
            let mut hit = Vec::new();
            for c in o.map.children(t) {
                let Some(w) = o.map.world_matrix(c) else { continue };
                let p = Vec2::new(w.w_axis.x, w.w_axis.z);
                let f = b.falloff(p);
                if f > 0.0 && sb::hash01(c.index() as i64, 7, dab.seed) < sb::rate(b.opacity * f, dab.dt) {
                    hit.push(c);
                    removed.insert(place(p));
                }
            }
            if !hit.is_empty() {
                s.placed.retain(|q| !removed.contains(&place(q.0)));
                o.map.execute(SceneCommand::DeleteNodes { nodes: hit }).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        self.mesh_templates.retain(|&n| o.map.is_node(n));
        if self.mesh_templates.is_empty() {
            return Err("keine Vorlagen – Objekte auswählen und „Aus Auswahl übernehmen“ (oder Strg+R)".into());
        }
        let s = self.stroke.as_mut().expect("Strich");
        let target = match s.target.filter(|&t| o.map.is_node(t)) {
            Some(t) => t,
            None => {
                let name = if m.target.trim().is_empty() { "meshBrush".to_string() } else { m.target.trim().to_string() };
                let out = o
                    .map
                    .execute(SceneCommand::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs: vec![("name".into(), name)] })
                    .map_err(|e| e.to_string())?;
                let t = out.created.ok_or("Zielgruppe nicht angelegt")?;
                s.target = Some(t);
                t
            }
        };
        let mut copies: Vec<scene::PlacedCopies> = Vec::new();
        let (lo, hi) = (m.min_dist.max(0.0), m.max_dist.max(m.min_dist));
        let area = std::f32::consts::PI * b.radius * b.radius;
        let cell = (lo * lo).max(0.25);
        let attempts = ((area / cell) * sb::rate(b.opacity, dab.dt)).ceil().clamp(0.0, 64.0) as u32;
        for k in 0..attempts {
            let r1 = sb::hash01(k as i64, 1, dab.seed);
            let r2 = sb::hash01(k as i64, 2, dab.seed);
            let a = r1 * std::f32::consts::TAU;
            let p = b.center + Vec2::new(a.cos(), a.sin()) * r2.sqrt() * b.radius;
            if sb::hash01(k as i64, 3, dab.seed) >= b.falloff(p) {
                continue;
            }
            let spacing = lo + (hi - lo) * sb::hash01(k as i64, 4, dab.seed);
            // Abstand: Mittel der Wunschabstände beider Objekte
            if s.placed.iter().any(|&(q, d)| q.distance(p) < (spacing + d) * 0.5) {
                continue;
            }
            let Some(y) = o.map.terrain_height_at(p.x, p.y) else { continue };
            let slope = o.map.terrain_slope_at(p.x, p.y).unwrap_or(0.0);
            if slope < m.slope_start || slope > m.slope_end {
                continue;
            }
            let template = self.mesh_templates[(sb::hash01(k as i64, 5, dab.seed) * self.mesh_templates.len() as f32) as usize % self.mesh_templates.len()];
            let yaw = if m.random_y { sb::hash01(k as i64, 6, dab.seed) * std::f32::consts::TAU } else { 0.0 };
            let mut rot = Quat::from_rotation_y(yaw);
            if m.align_to_terrain {
                let n = terrain_normal(&o.map, p);
                rot = Quat::from_rotation_arc(Vec3::Y, n) * rot;
            }
            let sc = m.scale_min + (m.scale_max - m.scale_min) * sb::hash01(k as i64, 8, dab.seed);
            let world = Mat4::from_scale_rotation_translation(Vec3::splat(sc), rot, Vec3::new(p.x, y, p.y));
            match copies.iter_mut().find(|c| c.source == template) {
                Some(c) => c.matrices.push(world),
                None => copies.push(scene::PlacedCopies { source: template, parent: Some(target), after: None, matrices: vec![world] }),
            }
            s.placed.push((p, spacing));
        }
        if !copies.is_empty() {
            o.map.insert_placed("Meshes malen", &copies).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ Zeichnen

    /// Pinselkreis (bzw. Quadrat) auf dem Terrain und das Info-Overlay.
    pub fn paint(&self, painter: &egui::Painter, o: &OpenMap, view: &View, accent: Color32) {
        if !self.window_open {
            return;
        }
        if self.shows_info() {
            paint_info(painter, o, view, &self.cfg.info_opts, self.hover);
        }
        if self.cfg.tab == BrushTab::Placement {
            self.procedural.paint(&self.cfg.procedural, painter, o, view, self.hover);
        }
        if !self.active {
            return;
        }
        let Some(h) = self.hover else { return };
        let b = &self.cfg.pen;
        let t = o.terrain.as_deref();
        let proj = |p: Vec2| -> Option<Pos2> {
            let y = t.and_then(|t| t.height_at_world(p.x, p.y)).unwrap_or(h.y) + 0.1;
            view.project(Vec3::new(p.x, y, p.y)).map(|q| Pos2::new(q.x, q.y))
        };
        let c = Vec2::new(h.x, h.z);
        let outline = |r: f32| -> Vec<Vec2> {
            match b.shape {
                PenShape::Round => (0..72).map(|i| c + Vec2::from_angle(i as f32 / 72.0 * std::f32::consts::TAU) * r).collect(),
                PenShape::Square => {
                    let corners = [Vec2::new(-r, -r), Vec2::new(r, -r), Vec2::new(r, r), Vec2::new(-r, r)];
                    (0..4).flat_map(|k| (0..16).map(move |j| c + corners[k].lerp(corners[(k + 1) % 4], j as f32 / 16.0))).collect()
                }
            }
        };
        let strong = if self.stroke.is_some() { 2.5 } else { 1.8 };
        for (r, stroke) in [(b.size, Stroke::new(strong, accent)), (b.size * b.hardness.clamp(0.0, 1.0), Stroke::new(1.0, accent.gamma_multiply(0.6)))] {
            if r < 0.05 {
                continue;
            }
            let pts: Vec<Option<Pos2>> = outline(r).into_iter().map(proj).collect();
            for k in 0..pts.len() {
                if let (Some(a), Some(b2)) = (pts[k], pts[(k + 1) % pts.len()]) {
                    painter.line_segment([a, b2], stroke);
                }
            }
        }
        if let Some(q) = proj(c) {
            painter.circle_filled(q, 2.5, accent);
        }
    }
}

/// Normale des Terrains an x/z.
fn terrain_normal(map: &scene::MapDocument, p: Vec2) -> Vec3 {
    let d = 1.0;
    let h = |dx: f32, dz: f32| map.terrain_height_at(p.x + dx, p.y + dz).unwrap_or(0.0);
    Vec3::new(h(-d, 0.0) - h(d, 0.0), 2.0 * d, h(0.0, -d) - h(0.0, d)).normalize_or(Vec3::Y)
}

/// Layer-Indizes eines CombinedLayers bzw. Layers.
pub fn texture_targets(o: &OpenMap, name: &str) -> Vec<usize> {
    let Some(l) = o.terrain_tex.layers.as_ref() else { return Vec::new() };
    if let Some(c) = l.combined.iter().find(|c| c.name == name) {
        return c.layers.iter().filter_map(|n| l.index_of(n)).collect();
    }
    l.index_of(name).into_iter().collect()
}

/// Ziel einer Foliage im FoliageMultiLayer.
#[derive(Clone, Copy, Debug)]
pub struct FoliageTarget {
    pub file_id: u32,
    pub num_channels: u32,
    pub type_bits: u32,
    /// 1-basiert.
    pub type_index: u32,
}

impl FoliageTarget {
    /// Pixelwert für Zustand `state` (Typindex in den unteren Bits, darüber der Zustand).
    pub fn value(&self, state: u32) -> u32 {
        let state_bits = self.num_channels.saturating_sub(self.type_bits);
        let s = state.min(terrain::grid::bit_mask(state_bits));
        if self.type_bits > 0 { self.type_index | (s << self.type_bits) } else { s }
    }

    /// Höchster Zustand.
    pub fn max_state(&self) -> u32 {
        terrain::grid::bit_mask(self.num_channels.saturating_sub(self.type_bits))
    }
}

pub fn foliage_target(map: &scene::MapDocument, name: &str) -> Option<FoliageTarget> {
    if name.is_empty() {
        return None;
    }
    map.plane_defs().into_iter().filter(|d| d.kind == PlaneKind::Foliage).find_map(|d| {
        let i = d.foliage_types.iter().position(|t| t == name)?;
        Some(FoliageTarget { file_id: d.file_id, num_channels: d.num_channels.max(1), type_bits: d.type_index_channels, type_index: i as u32 + 1 })
    })
}

/// Gewählte Kanalgruppe eines Info-Layers: wie im GE immer eine der Gruppen aus der i3d (farmlands → „Lands“),
/// ohne gültige Auswahl die erste. `None` = der Layer hat keine Gruppen.
pub fn info_group<'a>(def: &'a scene::PlaneDef, group: &str) -> Option<&'a scene::PlaneGroup> {
    def.group(group).or_else(|| def.groups.first())
}

/// (fileId, erster Kanal, Kanäle) eines Info-Layers (+ Gruppe; ohne Gruppen alle Kanäle).
pub fn info_target(map: &scene::MapDocument, layer: &str, group: &str) -> Option<(u32, u32, u32)> {
    let d = map.plane_defs().into_iter().find(|d| d.kind == PlaneKind::Info && d.name == layer)?;
    match info_group(&d, group) {
        Some(g) => Some((d.file_id, g.first_channel, g.num_channels.max(1))),
        None => Some((d.file_id, 0, d.num_channels.max(1))),
    }
}

/// Info-Layer-Werte rund um den Pinsel (ohne Pinsel auf dem Terrain: um die Bildmitte) einfärben.
fn paint_info(painter: &egui::Painter, o: &OpenMap, view: &View, opts: &InfoOptions, hover: Option<Vec3>) {
    let Some((fid, first, num)) = info_target(&o.map, &opts.layer, &opts.group) else { return };
    paint_plane(painter, o, view, fid, hover, |v| {
        let v = (v >> first) & terrain::grid::bit_mask(num);
        let alpha = if v == opts.value { 0.45 } else { 0.22 };
        (v > 0).then(|| crate::field_overlay::farmland_color(v).gamma_multiply(alpha))
    });
}

/// Färbt eine geladene Data Plane rund um den Pinsel nach ihren Werten ein.
pub fn paint_plane(painter: &egui::Painter, o: &OpenMap, view: &View, fid: u32, hover: Option<Vec3>, color: impl Fn(u32) -> Option<Color32>) {
    let (Some(img), Some(geo)) = (o.map.plane(fid), o.map.terrain_geo()) else { return };
    let m = sb::RasterMap::texels(geo, img.width(), img.height());
    let t = o.terrain.as_deref();
    let center = hover
        .or_else(|| crate::field_overlay::ray_terrain(t?, &view.ray(view.rect_min + view.size * 0.5)))
        .unwrap_or(view.eye);
    const R: i32 = 48;
    // Aus der Ferne gröbere Zellen, damit die Fläche im Bild nicht winzig wird
    let mut cell = (m.cell * 2.0).max(1.0);
    while cell * R as f32 * 2.0 < center.distance(view.eye) {
        cell *= 2.0;
    }
    let height = |x, z| t.and_then(|t| t.height_at_world(x, z)).unwrap_or(center.y) + 0.12;
    crate::field_overlay::paint_terrain_cells(painter, view, center, cell, R, height, |p| {
        let (px, py) = m.texel(p)?;
        color(img.get(px, py))
    });
}
