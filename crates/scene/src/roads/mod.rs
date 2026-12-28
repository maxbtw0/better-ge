//! Road Toolkit: Straßen aus Generierungs-Splines (Fahrbahn, Linien, Kreuzungen, Abschnitte, AI-Verkehr, Gelände).
//!
//! Aufbau in der Szene:
//! ```text
//! map/roads                 UserAttribute roadToolkit = Netz-Einstellungen (JSON)
//!   splines/road01          Generierungs-Spline, UserAttribute road = Einstellungen (JSON),
//!                           roadGround = ursprüngliches Gelände und zuletzt angewendeter Stand
//!   road01                  erzeugt, UserAttribute roadSource = Straßen-ID
//!   junction01              erzeugt (nur Kreisverkehr), UserAttribute roadJunction
//! ```
//! Erzeugt wird nur in direkte Kinder von `roads`. Eine woanders eingehängte Straße bleibt unberührt; beim nächsten
//! Generieren entsteht an der Spline eine neue. Verkehrs-Splines liegen unter dem Node mit
//! `onCreate = TrafficSystem.onCreate`, weil das Spiel sie nur dort liest [V mapUS, MapToolkitAI.lua].

mod build;
mod crossing;
mod ground;
mod layout;
mod mesh;
mod path;
mod pave;
mod profile;
mod walk;
mod traffic;
mod ways;
mod wear;

use serde::{Deserialize, Serialize};

pub use build::{guardrail_model, GenerateReport, RoadOverview, RoadRef, RoadShape, GROUND_ATTRIBUTE, ROADS_ATTRIBUTE, ROAD_ATTRIBUTE, SOURCE_ATTRIBUTE};
pub(crate) use build::{from_json, pairs, to_json, triple};
pub use ground::GroundPreview;
pub use layout::{Arm, JunctionInfo, Turn};
pub use walk::WalkCorner;
pub use path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoadKind {
    #[default]
    Main,
    Side,
    /// Feldweg: keine Linien, kein Verkehr.
    Track,
}

impl RoadKind {
    pub const ALL: [RoadKind; 3] = [Self::Main, Self::Side, Self::Track];

    pub fn label(self) -> &'static str {
        match self {
            Self::Main => t!("Main road"),
            Self::Side => t!("Side road"),
            Self::Track => t!("Dirt track"),
        }
    }

    /// Vorrang an Kreuzungen (größer = läuft durch).
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Main => 2,
            Self::Side => 1,
            Self::Track => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
    #[default]
    None,
    Solid,
    Dashed,
}

impl LineStyle {
    pub const ALL: [LineStyle; 3] = [Self::None, Self::Solid, Self::Dashed];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => t!("None##line"),
            Self::Solid => t!("Solid"),
            Self::Dashed => t!("Dashed"),
        }
    }
}

/// Fahrbahnmarkierung. Links/rechts in Richtung der Spline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lines {
    pub left: LineStyle,
    pub right: LineStyle,
    /// Mittellinie, linke und rechte Hälfte. Nur eine gesetzt = eine Linie genau in der Mitte.
    pub centre_left: LineStyle,
    pub centre_right: LineStyle,
    pub yellow_centre: bool,
    /// Strichbreite (m).
    pub width: f32,
    /// Abstand der Randlinie vom Fahrbahnrand (m).
    pub inset: f32,
    pub dash: f32,
    pub gap: f32,
}

impl Default for Lines {
    fn default() -> Self {
        Self {
            left: LineStyle::Solid,
            right: LineStyle::Solid,
            centre_left: LineStyle::Dashed,
            centre_right: LineStyle::None,
            yellow_centre: false,
            width: 0.12,
            inset: 0.3,
            dash: 4.0,
            gap: 8.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Left,
    #[default]
    Right,
    Both,
}

impl Side {
    pub const ALL: [Side; 3] = [Self::Left, Self::Right, Self::Both];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => t!("Left"),
            Self::Right => t!("Right"),
            Self::Both => t!("Both"),
        }
    }

    /// 0 = links, 1 = rechts.
    pub(crate) fn indices(self) -> &'static [usize] {
        match self {
            Self::Left => &[0],
            Self::Right => &[1],
            Self::Both => &[0, 1],
        }
    }
}

/// Vorgaben für Gehweg und Mittelinsel des Kreisverkehrs, siehe [`builtin_pavings`].
pub const SLABS: &str = "Platten";
pub const COBBLE: &str = "Kopfsteinpflaster";

fn slabs() -> String {
    SLABS.into()
}

/// Was ein Abschnitt an die Straße setzt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SectionKind {
    /// `paving`: Name eines Pflasters ([`Network::paving`]).
    Sidewalk { width: f32, height: f32, paving: String },
    /// `model` leer = erzeugte Leitplanke, sonst Elemente der Länge `length` aneinander, um `turn` Grad gedreht.
    /// `shift`: Mitte des Modells längs vor seinem Ursprung (m).
    Guardrail { offset: f32, model: String, length: f32, turn: f32, #[serde(default)] shift: f32 },
    /// `model`: i3d wie in `<File filename>`; leer = keine Pfosten.
    Posts { offset: f32, spacing: f32, closer_in_curves: bool, model: String },
    /// Mittelinsel: Die Fahrbahn wird um `width` breiter. Erhöht (Bordstein) oder als Sperrfläche.
    Island { width: f32, taper: f32, raised: bool, #[serde(default = "slabs")] paving: String },
}

impl SectionKind {
    /// Übliche Werte; `Posts` ohne Modell, weil es von der Map abhängt.
    pub fn sidewalk() -> Self {
        Self::Sidewalk { width: 1.8, height: 0.14, paving: slabs() }
    }

    pub fn guardrail() -> Self {
        Self::Guardrail { offset: 0.7, model: String::new(), length: 4.0, turn: 0.0, shift: 0.0 }
    }

    pub fn posts() -> Self {
        Self::Posts { offset: 0.5, spacing: 50.0, closer_in_curves: true, model: String::new() }
    }

    pub fn island() -> Self {
        Self::Island { width: 2.5, taper: 20.0, raised: true, paving: slabs() }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Sidewalk { .. } => t!("Sidewalk"),
            Self::Guardrail { .. } => t!("Guard rail"),
            Self::Posts { .. } => t!("Delineators"),
            Self::Island { .. } => t!("Traffic island"),
        }
    }
}

/// Teilstück einer Straße. `from`/`to` zählen in Edit Points der Spline (2,5 = Mitte zwischen Punkt 2 und 3): So
/// bleibt der Abschnitt liegen, wenn anderswo Punkte verschoben oder am Ende angehängt werden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub kind: SectionKind,
    pub side: Side,
    pub from: f32,
    pub to: f32,
}

/// Wirkung aufs Gelände beim Generieren.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ground {
    /// Gelände quer zur Straße waagerecht legen.
    pub level: bool,
    /// Höhenverlauf aus dem geglätteten Gelände; sonst genau aus der Höhe der Spline-Punkte.
    pub follow_terrain: bool,
    /// Glättung längs (m).
    pub smoothing: f32,
    /// Ebener Streifen neben der Fahrbahn (m).
    pub shoulder: f32,
    /// Breite der Böschung (m).
    pub slope: f32,
    pub clear_foliage: bool,
    pub foliage_margin: f32,
    /// Bodentextur unter der Straße (Name eines CombinedLayer oder Layer); leer = nicht ändern.
    pub texture: String,
    pub texture_margin: f32,
}

impl Default for Ground {
    fn default() -> Self {
        Self {
            level: true,
            follow_terrain: true,
            smoothing: 15.0,
            shoulder: 1.0,
            slope: 6.0,
            clear_foliage: true,
            foliage_margin: 0.5,
            texture: String::new(),
            texture_margin: 0.0,
        }
    }
}

/// Alter des Asphalts: Flicken und Risse. Feld- und Schotterwege haben keine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wear {
    /// Menge der Straßenflicken, 0 = keine, 1 = einer je 9 m.
    pub patches: f32,
    /// Maßstab der Flicken.
    pub size: f32,
    /// Anteil der Flicken mit Bitumenfuge.
    pub seams: f32,
    /// 0 = alle frisch, 1 = auch alte: im Ton näher an der Straße und am Rand ausgefranst.
    pub age: f32,
    /// Menge der Netzrisse.
    pub cracks: f32,
    /// Flicken überdecken die Linien.
    pub over_lines: bool,
    pub seed: u32,
}

impl Default for Wear {
    fn default() -> Self {
        Self { patches: 0.0, size: 1.0, seams: 0.25, age: 0.7, cracks: 0.0, over_lines: true, seed: 1 }
    }
}

/// Einstellungen einer Straße.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Road {
    /// Eindeutig in der Map, 0 = noch nicht vergeben.
    pub id: u32,
    pub kind: RoadKind,
    /// 1 oder 2.
    pub lanes: u8,
    pub one_way: bool,
    /// Fahrbahnbreite (m).
    pub width: f32,
    /// Name eines [`Surface`].
    pub surface: String,
    pub lines: Lines,
    pub traffic: bool,
    /// km/h.
    pub speed: f32,
    pub ground: Ground,
    pub sections: Vec<Section>,
    pub wear: Wear,
}

impl Default for Road {
    fn default() -> Self {
        Road::preset(RoadKind::Main, 2)
    }
}

impl Road {
    /// Übliche Werte je Straßenart.
    pub fn preset(kind: RoadKind, lanes: u8) -> Road {
        let two = lanes >= 2;
        let lines = match (kind, two) {
            (RoadKind::Main, true) => Lines::default(),
            (RoadKind::Main, false) => Lines { centre_left: LineStyle::None, ..Lines::default() },
            (RoadKind::Side, true) => Lines { left: LineStyle::None, right: LineStyle::None, dash: 3.0, gap: 6.0, ..Lines::default() },
            _ => Lines { left: LineStyle::None, right: LineStyle::None, centre_left: LineStyle::None, ..Lines::default() },
        };
        let width = match (kind, two) {
            (RoadKind::Main, true) => 7.5,
            (RoadKind::Main, false) => 4.0,
            (RoadKind::Side, true) => 6.0,
            (RoadKind::Side, false) => 3.5,
            (RoadKind::Track, _) => 3.5,
        };
        let surface = match kind {
            RoadKind::Main => "Asphalt dunkel",
            RoadKind::Side => "Asphalt hell",
            RoadKind::Track => "Feldweg Erde",
        };
        Road {
            id: 0,
            kind,
            lanes: if two { 2 } else { 1 },
            one_way: false,
            width,
            surface: surface.into(),
            lines,
            traffic: kind != RoadKind::Track,
            speed: match kind {
                RoadKind::Main => 80.0,
                RoadKind::Side => 50.0,
                RoadKind::Track => 20.0,
            },
            ground: Ground::default(),
            sections: Vec::new(),
            wear: Wear::default(),
        }
    }
}

/// Belag: Textur und die Bänder darauf. Bänder sind Anteile quer zur Fahrtrichtung (0 = oberer bzw. linker Bildrand).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Surface {
    pub name: String,
    pub diffuse: String,
    pub normal: String,
    pub specular: String,
    /// Fahrtrichtung waagerecht im Bild (sonst senkrecht).
    pub horizontal: bool,
    pub road: [f32; 2],
    /// Seitenstreifen, von außen nach innen.
    pub edge: Option<[f32; 2]>,
    /// Breite des Seitenstreifens auf der Straße (m).
    pub edge_width: f32,
    /// Mittelstreifen (Naht oder aufgemalte Linie in der Textur).
    pub centre: Option<[f32; 2]>,
    pub centre_width: f32,
    /// Länge einer Bildwiederholung (m).
    pub repeat: f32,
    /// Loser Belag (Erde, Schotter): Fahrspuren folgen in Kreuzungen der Kurve, und auf Asphalt liegt er über den Linien.
    pub loose: bool,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            name: String::new(),
            diffuse: String::new(),
            normal: String::new(),
            specular: String::new(),
            horizontal: true,
            road: [0.0, 1.0],
            edge: None,
            edge_width: 1.0,
            centre: None,
            centre_width: 0.3,
            repeat: 16.0,
            loose: false,
        }
    }
}

/// Mitgelieferte Beläge, alle aus dem Basegame (Bänder an den Texturen abgemessen).
pub fn builtin_surfaces() -> Vec<Surface> {
    let make = |name: &str, base: &str, road: [f32; 2], repeat: f32| Surface {
        name: name.into(),
        diffuse: format!("$data/maps/{base}_diffuse.png"),
        normal: format!("$data/maps/{base}_normal.png"),
        specular: format!("$data/maps/{base}_specular.png"),
        road,
        repeat,
        ..Default::default()
    };
    const US: &str = "mapUS/textures/buildings/infrastructure";
    const EU: &str = "mapEU/textures/buildings/infrastructure";
    const AS: &str = "mapAS/textures/buildings/infrastructure";
    vec![
        make("Asphalt dunkel", &format!("{US}/mainRoad"), [0.005, 0.49], 16.0),
        make("Asphalt rötlich", &format!("{US}/mainRoad"), [0.505, 0.99], 16.0),
        Surface { edge: Some([0.62, 0.54]), edge_width: 0.8, ..make("Asphalt hell", &format!("{EU}/roads"), [0.0, 0.54], 15.0) },
        make("Asphalt schwarz", &format!("{AS}/mainRoad"), [0.005, 0.49], 16.0),
        make("Asphalt alt", &format!("{EU}/sideRoads"), [0.04, 0.96], 16.0),
        make("Beton", &format!("{US}/mainRoadSecondary"), [0.505, 0.735], 16.0),
        make("Kopfsteinpflaster", &format!("{AS}/villageRoad"), [0.255, 0.495], 14.0),
        make("Natursteinpflaster", &format!("{AS}/villageRoad"), [0.505, 0.745], 14.0),
        make("Schotterweg", &format!("{US}/gravelRoad"), [0.0, 1.0], 14.0),
        make("Feldweg Erde", &format!("{EU}/dirtRoad01"), [0.0, 1.0], 14.0),
        make("Feldweg Grasnarbe", &format!("{US}/dirtRoad"), [0.0, 1.0], 14.0),
        Surface {
            normal: format!("$data/maps/{EU}/dirtRoad_normal.png"),
            specular: format!("$data/maps/{EU}/dirtRoad_specular.png"),
            ..make("Feldweg Fahrspuren", &format!("{EU}/dirtRoad02"), [0.0, 1.0], 14.0)
        },
    ]
    .into_iter()
    .map(|mut s| {
        s.loose = s.name == "Schotterweg" || s.name.starts_with("Feldweg");
        if s.name == "Feldweg Erde" {
            s.normal = format!("$data/maps/{EU}/dirtRoad_normal.png");
            s.specular = format!("$data/maps/{EU}/dirtRoad_specular.png");
        }
        s
    })
    .collect()
}

/// Anzeigename eines Belags oder Pflasters. Die mitgelieferten heißen in jeder Map gleich (deutsch), damit bestehende
/// Straßen ihren Belag behalten; übersetzt wird nur die Anzeige.
pub fn surface_label(name: &str) -> &str {
    match name {
        "Asphalt dunkel" => t!("Asphalt dark"),
        "Asphalt rötlich" => t!("Asphalt reddish"),
        "Asphalt hell" => t!("Asphalt light"),
        "Asphalt schwarz" => t!("Asphalt black"),
        "Asphalt alt" => t!("Asphalt old"),
        "Beton" => t!("Concrete"),
        "Kopfsteinpflaster" => t!("Cobblestone"),
        "Natursteinpflaster" => t!("Natural stone paving"),
        "Schotterweg" => t!("Gravel road"),
        "Feldweg Erde" => t!("Dirt track soil"),
        "Feldweg Grasnarbe" => t!("Dirt track grass strip"),
        "Feldweg Fahrspuren" => t!("Dirt track wheel ruts"),
        "Platten" => t!("Slabs"),
        _ => name,
    }
}

/// Mitgelieferte Pflaster für Gehwege und Inseln: `road` = Fläche, `edge` = Bordstein.
pub fn builtin_pavings() -> Vec<Surface> {
    const BASE: &str = "$data/maps/mapEU/textures/buildings/infrastructure/roads";
    [(SLABS, [0.636, 0.745]), (COBBLE, [0.757, 0.868])]
        .into_iter()
        .map(|(name, road)| Surface {
            name: name.into(),
            diffuse: format!("{BASE}_diffuse.png"),
            normal: format!("{BASE}_normal.png"),
            specular: format!("{BASE}_specular.png"),
            road,
            edge: Some([0.878, 0.922]),
            edge_width: 0.15,
            repeat: 13.6,
            ..Default::default()
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum JunctionKind {
    #[default]
    Crossing,
    Roundabout,
}

/// Was in der Mitte eines Kreisverkehrs liegt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CentreIsland {
    /// Bordstein und Pflaster ([`Junction::paving`]).
    #[default]
    Paved,
    /// Nichts: Der Platz gehört dem Nutzer, „Generieren“ lässt Gelände, Foliage und Boden dort in Ruhe.
    Free,
}

/// Vorfahrt der untergeordneten Zufahrten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    #[default]
    GiveWay,
    Stop,
    /// Rechts vor links: keine Wartelinien.
    Equal,
}

impl Control {
    pub const ALL: [Control; 3] = [Self::GiveWay, Self::Stop, Self::Equal];

    pub fn label(self) -> &'static str {
        match self {
            Self::GiveWay => t!("Yield"),
            Self::Stop => t!("Stop##sign"),
            Self::Equal => t!("Right before left"),
        }
    }
}

/// Wie Asphalt durch die Rundungen läuft. Loser Belag folgt immer der Kurve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flow {
    /// Ab 14 m Radius der Kurve nach.
    #[default]
    Auto,
    Straight,
    Curve,
}

impl Flow {
    pub const ALL: [Flow; 3] = [Self::Auto, Self::Straight, Self::Curve];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => t!("Automatic"),
            Self::Straight => t!("Straight on"),
            Self::Curve => t!("Follows the curve"),
        }
    }
}

/// Übergänge und Texturabschnitte aller Straßen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blending {
    /// Nach so vielen Metern zeigt der Belag eine zufällige andere Stelle der Textur.
    pub section: f32,
    /// Überblendung zwischen Einmündungen und bei gleichem Belag (m).
    pub width: f32,
    /// Unregelmäßigkeit der Übergänge.
    pub wobble: f32,
    /// Vereinfachung des Netzes, 0 = volles Raster.
    pub detail: f32,
}

impl Default for Blending {
    fn default() -> Self {
        Self { section: 11.0, width: 2.2, wobble: 0.5, detail: 1.0 }
    }
}

/// Abbiegestreifen, Zebrastreifen und Belagswechsel einer Zufahrt.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArmSettings {
    pub road: u32,
    /// Zufahrt liegt von der Kreuzung aus in Spline-Richtung.
    pub forward: bool,
    pub left: bool,
    pub right: bool,
    /// Länge des Streifens ohne Verziehung (m).
    pub length: f32,
    pub zebra: bool,
    /// Breite des Überwegs in Fahrtrichtung (m).
    pub zebra_width: f32,
    /// Abstand des Zebrastreifens vom Ende der Eckausrundung (m).
    pub zebra_gap: f32,
    /// Eigener Eckradius (m), 0 = wie die Kreuzung.
    pub radius: f32,
    /// Beginn des eigenen Belags (m): 0 = am Rand der Kreuzung, negativ = erst in der Hauptstraße.
    pub cut: f32,
    /// Breite des Belagswechsels (m), 0 = Schnitt wie mit der Säge.
    pub soft: f32,
    /// Bitumenfuge am Belagswechsel.
    pub seam: bool,
    /// Loser Belag auf fester Straße: Deren Randlinie läuft durchgezogen darunter weiter, statt vorher aufzuhören.
    pub line: bool,
}

impl Default for ArmSettings {
    fn default() -> Self {
        Self { road: 0, forward: true, left: false, right: false, length: 30.0, zebra: false, zebra_width: 3.0, zebra_gap: 0.5, radius: 0.0, cut: -1.6, soft: 2.2, seam: false, line: false }
    }
}

/// Einstellungen einer Kreuzung, über ihre Lage wiedergefunden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Junction {
    pub pos: [f32; 2],
    pub kind: JunctionKind,
    pub control: Control,
    /// Eckausrundung (m).
    pub radius: f32,
    /// Außenradius des Kreisverkehrs (m).
    pub ring_radius: f32,
    pub ring_width: f32,
    /// Randlinie der durchgehenden Straße gestrichelt über die Einmündung führen.
    pub guide: bool,
    pub arms: Vec<ArmSettings>,
    /// Gehwege um die Ecken führen.
    pub walk: bool,
    /// So weit läuft der Gehweg hinter der Ecke weiter, wenn die andere Straße selbst keinen hat (m).
    pub walk_length: f32,
    /// Ecken ohne Gehweg, als Paar der beiden Zufahrten (Straße, in Spline-Richtung).
    pub walk_off: Vec<[(u32, bool); 2]>,
    pub island: CentreIsland,
    /// Pflaster der Mittelinsel im Kreisverkehr.
    pub paving: String,
    /// Belag der Kreuzung, leer = wie die Hauptstraße.
    pub core: String,
    pub flow: Flow,
    /// Breite der Abbiegestreifen (m), 0 = wie die Fahrstreifen.
    pub lane_width: f32,
    /// Verziehung der Abbiegestreifen (m).
    pub taper: f32,
    /// Pfeile vor der Kreuzung.
    pub arrows: bool,
}

impl Default for Junction {
    fn default() -> Self {
        Self { pos: [0.0; 2], kind: Default::default(), control: Default::default(), radius: 8.0, ring_radius: 16.0, ring_width: 7.0, guide: true, arms: Vec::new(), walk: true, walk_length: 6.0, walk_off: Vec::new(), island: Default::default(), paving: COBBLE.into(), core: String::new(), flow: Flow::Auto, lane_width: 0.0, taper: 20.0, arrows: true }
    }
}

impl Junction {
    /// Mitte und Radius der Mittelinsel, wenn sie frei bleibt.
    pub(crate) fn free_island(&self) -> Option<(glam::Vec2, f32)> {
        let free = self.kind == JunctionKind::Roundabout && self.island == CentreIsland::Free;
        free.then(|| (self.pos.into(), self.island_radius()))
    }

    fn island_radius(&self) -> f32 {
        self.outer_radius() - self.lane_width()
    }

    pub(crate) fn outer_radius(&self) -> f32 {
        self.ring_radius.max(8.0)
    }

    pub(crate) fn lane_width(&self) -> f32 {
        self.ring_width.clamp(3.0, self.outer_radius() - 2.0)
    }

    pub fn arm(&self, road: u32, forward: bool) -> ArmSettings {
        let found = self.arms.iter().find(|a| a.road == road && a.forward == forward);
        found.copied().unwrap_or(ArmSettings { road, forward, ..Default::default() })
    }

    pub fn set_arm(&mut self, arm: ArmSettings) {
        self.arms.retain(|a| (a.road, a.forward) != (arm.road, arm.forward));
        self.arms.push(arm);
    }
}

/// Einstellungen des ganzen Netzes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    pub left_hand_traffic: bool,
    /// Eigene Beläge dieser Map.
    pub surfaces: Vec<Surface>,
    /// Eigene Pflaster dieser Map (Gehwege, Inseln).
    pub pavings: Vec<Surface>,
    pub junctions: Vec<Junction>,
    pub blending: Blending,
}

impl Default for Network {
    fn default() -> Self {
        Self { left_hand_traffic: false, surfaces: Vec::new(), pavings: Vec::new(), junctions: Vec::new(), blending: Blending::default() }
    }
}

/// Größter Abstand, über den Kreuzungseinstellungen ihrer Kreuzung folgen (m).
pub const JUNCTION_MATCH: f32 = 25.0;
/// Fangabstand eines Straßenendes zum Rand einer anderen Straße (m).
pub const SNAP: f32 = 3.0;

impl Network {
    /// Belag nach Name: eigene vor mitgelieferten.
    pub fn surface(&self, name: &str) -> Surface {
        let own = self.surfaces.iter().find(|s| s.name == name).cloned();
        own.or_else(|| builtin_surfaces().into_iter().find(|s| s.name == name)).unwrap_or_else(|| builtin_surfaces().swap_remove(0))
    }

    /// Belag einer Straße. Auf Feldwegen gilt auch ein eigener Belag als lose.
    pub fn road_surface(&self, road: &Road) -> Surface {
        let mut s = self.surface(&road.surface);
        s.loose |= road.kind == RoadKind::Track;
        s
    }

    /// Pflaster nach Name: eigene vor mitgelieferten. `Slabs` und `Cobble` stammen aus der ersten Fassung.
    pub fn paving(&self, name: &str) -> Surface {
        let name = match name {
            "Slabs" => SLABS,
            "Cobble" => COBBLE,
            n => n,
        };
        let own = self.pavings.iter().find(|s| s.name == name).cloned();
        own.or_else(|| builtin_pavings().into_iter().find(|s| s.name == name)).unwrap_or_else(|| builtin_pavings().swap_remove(0))
    }

    /// Index der Einstellungen zur Kreuzung an `pos`.
    pub fn junction_index(&self, pos: glam::Vec2) -> Option<usize> {
        let distance = |j: &Junction| glam::Vec2::from(j.pos).distance(pos);
        let best = (0..self.junctions.len()).min_by(|&a, &b| distance(&self.junctions[a]).total_cmp(&distance(&self.junctions[b])))?;
        (distance(&self.junctions[best]) <= JUNCTION_MATCH).then_some(best)
    }

    /// Mittelinseln aller Kreisverkehre: Mitte und Radius.
    pub(crate) fn islands(&self) -> Vec<(glam::Vec2, f32)> {
        self.junctions.iter().filter(|j| j.kind == JunctionKind::Roundabout).map(|j| (j.pos.into(), j.island_radius())).collect()
    }

    pub fn junction_at(&self, pos: glam::Vec2) -> Junction {
        let mut j = self.junction_index(pos).map(|i| self.junctions[i].clone()).unwrap_or_default();
        j.pos = pos.into();
        j
    }

    pub fn set_junction(&mut self, j: Junction) {
        match self.junction_index(j.pos.into()) {
            Some(i) => self.junctions[i] = j,
            None => self.junctions.push(j),
        }
    }
}
