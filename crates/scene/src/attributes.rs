//! Typed node attributes as shown by GE's attribute panel (tabs Transform / Form or Licht / Sichtbarkeit Bedingungen /
//! Benutzerattribute), combined values, index path, rigid body and user attributes.
//!
//! XML names come from mapUS, the 5.079 basegame i3ds and the attribute-name strings of GE 10.0.14
//! (`editor.exe` writes them in one block: `lockedgroup … debugMarkerType debugMarkerColor minClipDistance
//! objectMask … buildNavMeshMask doubleSided materialHolder terrainDecal renderedInViewports distanceBlending
//! occluder`, masks with `0x%x`). [`FieldSpec::verified`] marks name *and* default as seen in real files;
//! everything else is a hypothesis (see `docs/format/i3d-scene.md`).
//!
//! Writing follows GE: a value equal to the default removes the attribute ([`FieldKind::Bool`] with
//! `always` is the exception: GE writes `castsShadows`/`receiveShadows` on every shape).

use std::collections::{BTreeMap, HashMap};

use crate::command::Command;
use crate::history;
use crate::document::MapDocument;
use crate::graph::NodeKind;
use crate::math::fmt_g;
use glam::Mat4;
use crate::{NodeId, SceneError};

/// Tab of GE's attribute panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Transform,
    /// "Form" (shape).
    Shape,
    /// "Licht" (only for `<Light>`, replaces "Form").
    Light,
    /// "Höhenmanipulator" (only for `<PPHeightManipulator>`).
    HeightManipulator,
    /// "Sichtbarkeit Bedingungen".
    Visibility,
    /// "Rigid Body" (only shown while the node is a rigid body).
    RigidBody,
}

/// Value type and default of an attribute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    /// `"true"`/`"false"`. `always`: written even when equal to the default.
    Bool { default: bool, always: bool },
    /// Number; `default: None` = optional (absent means "not set", empty input removes).
    Num { default: Option<f64>, int: bool },
    /// Bit mask written as `0x%x` (GE); also reads decimal. Always optional (absent = engine default).
    Hex,
    /// Bit mask with a known default: absent = `default`, writing the default removes the attribute.
    HexDefault { default: u32 },
    /// Free text (optional).
    Text,
    /// Number that is shown with `default` when absent and always written once edited (GE writes the light
    /// parameters on every light).
    NumAlways { default: f64, int: bool },
    /// One of fixed options (always written); absent = `default`.
    Choice { options: &'static [&'static str], default: &'static str },
    /// `"r g b"` (linear, always written); absent = `default`.
    Color { default: [f64; 3] },
}

/// Which node types show a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applies {
    Any,
    Shape,
    /// TransformGroup-like nodes with physics/LOD (TransformGroup, Shape).
    Group,
    Light,
    HeightManipulator,
}

impl Applies {
    pub fn matches(self, kind: NodeKind) -> bool {
        match self {
            Applies::Any => true,
            Applies::Shape => kind == NodeKind::Shape,
            Applies::Group => matches!(kind, NodeKind::Shape | NodeKind::TransformGroup),
            Applies::Light => kind == NodeKind::Light,
            Applies::HeightManipulator => kind == NodeKind::HeightManipulator,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldSpec {
    /// XML attribute name.
    pub name: &'static str,
    /// GE label (German UI).
    pub label: &'static str,
    pub tab: Tab,
    pub kind: FieldKind,
    pub applies: Applies,
    /// Name and default verified in real files ([V]); otherwise [H].
    pub verified: bool,
}

const fn f(name: &'static str, label: &'static str, tab: Tab, kind: FieldKind, applies: Applies, verified: bool) -> FieldSpec {
    FieldSpec { name, label, tab, kind, applies, verified }
}

const fn b(default: bool) -> FieldKind {
    FieldKind::Bool { default, always: false }
}

/// Defaults of a light without the attribute.
pub const LIGHT_RANGE: f32 = 500.0;
pub const LIGHT_CONE_ANGLE: f32 = 60.0;

const fn light_num(default: f64) -> FieldKind {
    FieldKind::NumAlways { default, int: false }
}

/// `type` of `<Light>` (GE 10.0.14 knows `ambient` too, `editor.exe` strings).
pub const LIGHT_TYPES: &[&str] = &["point", "spot", "directional", "ambient"];
/// Choices of "Shadow Map Auflösung".
pub const SHADOW_MAP_RESOLUTIONS: &[&str] = &["128", "256", "512", "1024", "2048", "4096"];

/// Default `clipDistance` (GE shows 1000000 without attribute, T6).
pub const DEFAULT_CLIP_DISTANCE: f64 = 1_000_000.0;

/// Default of `collisionFilterGroup` / `collisionFilterMask` (see [`crate::collision::DEFAULT_FILTER`]).
const FILTER: FieldKind = FieldKind::HexDefault { default: crate::collision::DEFAULT_FILTER };

const fn num(default: f64) -> FieldKind {
    FieldKind::Num { default: Some(default), int: false }
}

/// Simple fields in panel order. Composite fields (rigid body, visibility, transform) are handled separately.
pub const FIELDS: &[FieldSpec] = &[
    // ---- Transform
    f("lockedgroup", i18n::tn!("Locked group"), Tab::Transform, b(false), Applies::Any, true),
    f("clipDistance", i18n::tn!("Clip distance"), Tab::Transform, FieldKind::Num { default: Some(DEFAULT_CLIP_DISTANCE), int: false }, Applies::Any, true),
    f("minClipDistance", i18n::tn!("Min clip distance"), Tab::Transform, FieldKind::Num { default: Some(0.0), int: false }, Applies::Any, false),
    f("objectMask", i18n::tn!("Object mask (hex)"), Tab::Transform, FieldKind::HexDefault { default: 0 }, Applies::Any, true),
    f("debugMarkerType", i18n::tn!("Marker type"), Tab::Transform, FieldKind::Text, Applies::Any, false),
    f("debugMarkerColor", i18n::tn!("Marker color"), Tab::Transform, FieldKind::Text, Applies::Any, false),
    f("lodDistance", "LOD", Tab::Transform, FieldKind::Text, Applies::Group, true),
    f("joint", i18n::tn!("Joint"), Tab::Transform, b(false), Applies::Group, true),
    // ---- Form
    f("castsShadows", i18n::tn!("Cast Shadowmap"), Tab::Shape, FieldKind::Bool { default: false, always: true }, Applies::Shape, true),
    f("receiveShadows", i18n::tn!("Receive shadows"), Tab::Shape, FieldKind::Bool { default: false, always: true }, Applies::Shape, true),
    f("nonRenderable", i18n::tn!("Not renderable"), Tab::Shape, b(false), Applies::Shape, true),
    f("distanceBlending", i18n::tn!("Distance transition"), Tab::Shape, b(true), Applies::Shape, true),
    f("renderedInViewports", i18n::tn!("Rendered in viewports"), Tab::Shape, b(true), Applies::Shape, true),
    f("occluder", i18n::tn!("Occluder mesh"), Tab::Shape, b(false), Applies::Shape, true),
    f("terrainDecal", i18n::tn!("Terrain decal"), Tab::Shape, b(false), Applies::Shape, true),
    f("doubleSided", i18n::tn!("Double sided"), Tab::Shape, b(false), Applies::Shape, true),
    f("materialHolder", i18n::tn!("Material holder"), Tab::Shape, b(false), Applies::Shape, true),
    f("buildNavMeshMask", i18n::tn!("Build Nav Mesh Mask (Hex)"), Tab::Shape, FieldKind::Hex, Applies::Shape, false),
    f("decalLayer", i18n::tn!("Decal layer"), Tab::Shape, FieldKind::Num { default: Some(0.0), int: true }, Applies::Shape, false),
    // ---- Sichtbarkeit Bedingungen
    f("minuteOfDayStart", i18n::tn!("Minute of day (start)"), Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("minuteOfDayEnd", i18n::tn!("Minute of day (end)"), Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("dayOfYearStart", i18n::tn!("Day of year (start)"), Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("dayOfYearEnd", i18n::tn!("Day of year (end)"), Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("weatherRequiredMask", i18n::tn!("Weather required mask (hex)"), Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("weatherPreventMask", i18n::tn!("Weather prevent mask (hex)"), Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("viewerSpacialityRequiredMask", i18n::tn!("Viewer Spaciality Required Mask (Hex)"), Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("viewerSpacialityPreventMask", i18n::tn!("Viewer Spaciality Prevent Mask (Hex)"), Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("renderInvisible", i18n::tn!("Render invisible"), Tab::Visibility, b(false), Applies::Any, true),
    f("visibleShaderParameter", i18n::tn!("Visible shader parameters"), Tab::Visibility, FieldKind::Num { default: None, int: false }, Applies::Any, false),
    // ---- Rigid Body (Namen: Basegame + editor.exe; Standardwerte: GE-Panel eines neuen Rigid Body, nie im Basegame
    // geschrieben → beim Standardwert entfernt)
    f("compound", i18n::tn!("Compound"), Tab::RigidBody, b(false), Applies::Group, true),
    f("compoundChild", i18n::tn!("Compound child"), Tab::RigidBody, b(false), Applies::Group, true),
    f("collision", i18n::tn!("Collision"), Tab::RigidBody, b(true), Applies::Group, true),
    f("trigger", i18n::tn!("Trigger##physics"), Tab::RigidBody, b(false), Applies::Group, true),
    f("collisionFilterGroup", i18n::tn!("Collision filter group (hex)"), Tab::RigidBody, FILTER, Applies::Group, false),
    f("collisionFilterMask", i18n::tn!("Collision filter mask (hex)"), Tab::RigidBody, FILTER, Applies::Group, false),
    f("restitution", i18n::tn!("Restitution"), Tab::RigidBody, num(0.0), Applies::Group, true),
    f("staticFriction", i18n::tn!("Static friction"), Tab::RigidBody, num(0.5), Applies::Group, true),
    f("dynamicFriction", i18n::tn!("Dynamic friction"), Tab::RigidBody, num(0.5), Applies::Group, true),
    f("linearDamping", i18n::tn!("Linear Damping"), Tab::RigidBody, num(0.0), Applies::Group, true),
    f("angularDamping", i18n::tn!("Angular Damping"), Tab::RigidBody, num(0.01), Applies::Group, false),
    f("density", i18n::tn!("Density"), Tab::RigidBody, num(1.0), Applies::Group, true),
    f("solverIterationCount", i18n::tn!("Solver Iterations"), Tab::RigidBody, FieldKind::Num { default: Some(4.0), int: true }, Applies::Group, false),
    // ---- Licht (Namen: mapUS, Basegame, editor.exe; Standardwerte: GE 10.0.14 „Erstellen → Licht“, samples/lichter.i3d)
    f("type", i18n::tn!("Type"), Tab::Light, FieldKind::Choice { options: LIGHT_TYPES, default: "point" }, Applies::Light, true),
    f("emitDiffuse", i18n::tn!("Diffuse"), Tab::Light, FieldKind::Bool { default: true, always: true }, Applies::Light, true),
    f("emitSpecular", i18n::tn!("Specular"), Tab::Light, FieldKind::Bool { default: true, always: true }, Applies::Light, true),
    f("scattering", i18n::tn!("Light scattering"), Tab::Light, b(false), Applies::Light, true),
    f("scatteringIntensity", i18n::tn!("Scattering intensity"), Tab::Light, light_num(1.0), Applies::Light, false),
    f("scatteringConeAngle", i18n::tn!("Scattering cone angle"), Tab::Light, light_num(0.0), Applies::Light, false),
    f("range", i18n::tn!("Range"), Tab::Light, light_num(LIGHT_RANGE as f64), Applies::Light, true),
    f("color", i18n::tn!("Color"), Tab::Light, FieldKind::Color { default: [1.0, 1.0, 1.0] }, Applies::Light, true),
    f("coneAngle", i18n::tn!("Cone angle"), Tab::Light, light_num(LIGHT_CONE_ANGLE as f64), Applies::Light, true),
    f("iesProfileFileId", i18n::tn!("IES profile (file ID)"), Tab::Light, FieldKind::Num { default: None, int: true }, Applies::Light, false),
    f("dropOff", i18n::tn!("Drop off"), Tab::Light, light_num(5.0), Applies::Light, true),
    f("castShadowMap", i18n::tn!("Cast Shadow Map"), Tab::Light, b(false), Applies::Light, true),
    f("depthMapBias", i18n::tn!("Shadow map bias"), Tab::Light, light_num(0.0012), Applies::Light, true),
    f("depthMapSlopeScaleBias", i18n::tn!("Shadow Map Slope Scale Bias"), Tab::Light, light_num(2.0), Applies::Light, true),
    f("depthMapSlopeClamp", i18n::tn!("Shadow Map Slope Clamp"), Tab::Light, light_num(0.0005), Applies::Light, true),
    f("depthMapResolution", i18n::tn!("Shadow map resolution"), Tab::Light, FieldKind::Choice { options: SHADOW_MAP_RESOLUTIONS, default: "1024" }, Applies::Light, true),
    f("shadowFarDistance", i18n::tn!("Shadow far distance"), Tab::Light, light_num(1000.0), Applies::Light, true),
    f("shadowExtrusionDistance", i18n::tn!("Shadow extrusion distance"), Tab::Light, light_num(200.0), Applies::Light, true),
    f("numShadowMapSplits", i18n::tn!("Shadow Map Num Splits"), Tab::Light, FieldKind::NumAlways { default: 1.0, int: true }, Applies::Light, true),
    f("shadowMapSplitDistancesParameter", i18n::tn!("Auto Split Distance Parameter"), Tab::Light, light_num(0.9), Applies::Light, true),
    f("lastShadowMapSplitBboxMin", i18n::tn!("Fixed Bbox Min (x,y,z)"), Tab::Light, FieldKind::Text, Applies::Light, true),
    f("lastShadowMapSplitBboxMax", i18n::tn!("Fixed Bbox Max (x,y,z)"), Tab::Light, FieldKind::Text, Applies::Light, true),
    f("softShadowsLightSize", i18n::tn!("Soft shadows light size"), Tab::Light, light_num(0.5), Applies::Light, true),
    f("softShadowsLightDistance", i18n::tn!("Soft shadows light distance"), Tab::Light, light_num(15.0), Applies::Light, true),
    f("softShadowsDepthBiasFactor", i18n::tn!("Soft shadows depth bias factor"), Tab::Light, light_num(1.0), Applies::Light, true),
    f("softShadowsMaxPenumbraSize", i18n::tn!("Soft shadows max penumbra size"), Tab::Light, light_num(0.5), Applies::Light, true),
    // ---- Höhenmanipulator (T27)
    f("noiseSeed", i18n::tn!("Noise seed"), Tab::HeightManipulator, FieldKind::NumAlways { default: 1.0, int: true }, Applies::HeightManipulator, true),
    f("noiseFrequency", i18n::tn!("Noise frequency"), Tab::HeightManipulator, light_num(0.25), Applies::HeightManipulator, true),
    f("noisePersistence", i18n::tn!("Noise persistence"), Tab::HeightManipulator, light_num(0.6), Applies::HeightManipulator, true),
    f("noiseOctave", i18n::tn!("Noise octaves"), Tab::HeightManipulator, FieldKind::NumAlways { default: 8.0, int: true }, Applies::HeightManipulator, true),
    f("falloff", i18n::tn!("Edge falloff"), Tab::HeightManipulator, light_num(0.0), Applies::HeightManipulator, true),
    f("falloffEdge", i18n::tn!("Edge falloff border weight"), Tab::HeightManipulator, light_num(0.0), Applies::HeightManipulator, true),
];

/// Attributes GE writes only for one light type (`coneAngle`/`dropOff` on spots, the split parameters on directional
/// lights, samples/lichter.i3d). Switching the type in the panel adds the missing ones with their defaults.
pub fn light_type_attrs(kind: &str) -> &'static [&'static str] {
    match kind {
        "spot" => &["coneAngle", "dropOff"],
        "directional" => &["numShadowMapSplits", "shadowMapSplitDistancesParameter"],
        _ => &[],
    }
}

/// Field by XML name.
pub fn field(name: &str) -> Option<&'static FieldSpec> {
    static BY_NAME: std::sync::LazyLock<std::collections::HashMap<&str, &FieldSpec>> =
        std::sync::LazyLock::new(|| FIELDS.iter().rev().map(|f| (f.name, f)).collect());
    BY_NAME.get(name).copied()
}

/// Fields of a tab that apply to a node kind, in panel order.
pub fn fields_for(tab: Tab, kind: NodeKind) -> impl Iterator<Item = &'static FieldSpec> {
    FIELDS.iter().filter(move |f| f.tab == tab && f.applies.matches(kind))
}

/// Parsed attribute value.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Bool(bool),
    Num(f64),
    Hex(u32),
    Text(String),
    /// `"r g b"` ([`FieldKind::Color`]).
    Color([f64; 3]),
    /// Optional field without attribute.
    Unset,
}

/// `"r g b"` (extra components such as alpha are ignored).
pub fn parse_color(s: &str) -> Option<[f64; 3]> {
    let v: Vec<f64> = s.split_ascii_whitespace().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (v.len() >= 3).then(|| [v[0], v[1], v[2]])
}

/// GE writes colors as three `%g` numbers (`color="0.25 0.177083 0.03125"`).
pub fn fmt_color(c: [f64; 3]) -> String {
    c.map(|v| fmt_g(v as f32)).join(" ")
}

/// Parse a mask: `0x…` (GE) or decimal.
pub fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

/// Mask typed by the user: always hexadecimal, with or without `0x`.
pub fn parse_hex_input(s: &str) -> Option<u32> {
    let s = s.trim();
    u32::from_str_radix(s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s), 16).ok()
}

/// GE's mask format (`0x%x`).
pub fn fmt_hex(v: u32) -> String {
    format!("0x{v:x}")
}

fn fmt_num(v: f64, int: bool) -> String {
    if int {
        format!("{}", v.round() as i64)
    } else {
        fmt_g(v as f32)
    }
}

impl FieldSpec {
    /// Value of the field for a raw attribute (`None` = absent → default / [`FieldValue::Unset`]).
    pub fn parse(&self, raw: Option<&str>) -> FieldValue {
        match (self.kind, raw) {
            (FieldKind::Bool { default, .. }, r) => FieldValue::Bool(r.map_or(default, |v| v.trim() == "true")),
            (FieldKind::Num { default, .. }, r) => match r.and_then(|v| v.trim().parse::<f64>().ok()).or(default) {
                Some(v) => FieldValue::Num(v),
                None => FieldValue::Unset,
            },
            (FieldKind::Hex, Some(v)) => parse_hex(v).map_or(FieldValue::Unset, FieldValue::Hex),
            (FieldKind::HexDefault { default }, r) => FieldValue::Hex(r.and_then(parse_hex).unwrap_or(default)),
            (FieldKind::Text, Some(v)) => FieldValue::Text(v.to_string()),
            (FieldKind::NumAlways { default, .. }, r) => FieldValue::Num(r.and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(default)),
            (FieldKind::Choice { default, .. }, r) => FieldValue::Text(r.map_or(default, str::trim).to_string()),
            (FieldKind::Color { default }, r) => FieldValue::Color(r.and_then(parse_color).unwrap_or(default)),
            (_, None) => FieldValue::Unset,
        }
    }

    /// Attribute text for a value; `None` = remove the attribute (default / unset).
    pub fn format(&self, value: &FieldValue) -> Option<String> {
        match (self.kind, value) {
            (_, FieldValue::Unset) => None,
            (FieldKind::Bool { default, always }, FieldValue::Bool(v)) => (always || *v != default).then(|| v.to_string()),
            (FieldKind::Num { default, int }, FieldValue::Num(v)) => {
                let s = fmt_num(*v, int);
                match default {
                    Some(d) if s == fmt_num(d, int) => None,
                    _ => Some(s),
                }
            }
            (FieldKind::Hex, FieldValue::Hex(v)) => Some(fmt_hex(*v)),
            (FieldKind::HexDefault { default }, FieldValue::Hex(v)) => (*v != default).then(|| fmt_hex(*v)),
            (FieldKind::Text, FieldValue::Text(t)) => (!t.trim().is_empty()).then(|| t.clone()),
            (FieldKind::NumAlways { int, .. }, FieldValue::Num(v)) => Some(fmt_num(*v, int)),
            (FieldKind::Choice { .. }, FieldValue::Text(t)) => Some(t.trim().to_string()),
            (_, FieldValue::Color(c)) => Some(fmt_color(*c)),
            // mismatched kinds: keep raw text where possible
            (_, FieldValue::Text(t)) => (!t.trim().is_empty()).then(|| t.clone()),
            (_, FieldValue::Num(v)) => Some(fmt_g(*v as f32)),
            (_, FieldValue::Hex(v)) => Some(fmt_hex(*v)),
            (_, FieldValue::Bool(v)) => Some(v.to_string()),
        }
    }
}

/// GE's "Rigid Body" choice, stored as boolean flags `static` / `dynamic` / `kinematic` [V names].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RigidBody {
    #[default]
    None,
    Static,
    Dynamic,
    Kinematic,
}

impl RigidBody {
    pub const ALL: [RigidBody; 4] = [RigidBody::None, RigidBody::Static, RigidBody::Dynamic, RigidBody::Kinematic];

    pub fn label(self) -> &'static str {
        match self {
            RigidBody::None => t!("None##marker"),
            RigidBody::Static => t!("Static"),
            RigidBody::Dynamic => t!("Dynamic"),
            RigidBody::Kinematic => t!("Kinematic"),
        }
    }

    fn attr(self) -> Option<&'static str> {
        match self {
            RigidBody::None => None,
            RigidBody::Static => Some("static"),
            RigidBody::Dynamic => Some("dynamic"),
            RigidBody::Kinematic => Some("kinematic"),
        }
    }
}

/// Attributes that make up GE's visibility condition (presence of any = own condition, "Parent verwenden" off) [H].
pub const VISIBILITY_CONDITION_ATTRS: &[&str] = &[
    "minuteOfDayStart",
    "minuteOfDayEnd",
    "dayOfYearStart",
    "dayOfYearEnd",
    "weatherRequiredMask",
    "weatherPreventMask",
    "viewerSpacialityRequiredMask",
    "viewerSpacialityPreventMask",
    "renderInvisible",
    "visibleShaderParameter",
];

/// "Kombinierte Werte" of GE's Transform tab (display only; the viewport does not apply them, T6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combined {
    /// [H] minimum of `clipDistance` over the node and its ancestors (absent = 1000000).
    pub clip_distance: f64,
    /// [H] maximum of `minClipDistance` over the node and its ancestors (absent = 0).
    pub min_clip_distance: f64,
    /// [H] AND of all explicit `objectMask` values on the path (`None` = none set).
    pub object_mask: Option<u32>,
}

/// One `<Attribute name type value/>` of a node's `<UserAttribute>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAttr {
    /// The `<Attribute>` element.
    pub element: NodeId,
    pub name: String,
    /// `boolean`, `integer`, `float`, `string`, `scriptCallback` (mapUS).
    pub kind: String,
    pub value: String,
}

/// Types of user attributes seen in mapUS (GE's choice list).
pub const USER_ATTR_TYPES: &[&str] = &["boolean", "integer", "float", "string", "scriptCallback"];

/// Change of a user attribute: (type, value), or `None` to remove it.
#[derive(Clone, Debug, PartialEq)]
pub struct UserAttrEdit {
    pub node: NodeId,
    pub name: String,
    pub value: Option<(String, String)>,
}

/// See [`MapDocument::rigid_body`].
pub(crate) fn rigid_body_of(d: &i3dxml::Document, node: NodeId) -> RigidBody {
    let t = |k: &str| d.get_raw(node, k).is_some_and(|v| v.trim() == "true");
    if t("static") {
        RigidBody::Static
    } else if t("dynamic") {
        RigidBody::Dynamic
    } else if t("kinematic") {
        RigidBody::Kinematic
    } else {
        RigidBody::None
    }
}

fn user_attribute_node_id(d: &i3dxml::Document, el: NodeId) -> Option<u32> {
    d.get_raw(el, "nodeId")?.trim().parse().ok()
}

fn find_user_attribute(d: &i3dxml::Document, el: NodeId, name: &str) -> Option<NodeId> {
    d.children(el).find(|&c| d.tag(c) == "Attribute" && d.get(c, "name").unwrap_or_default() == name)
}

impl MapDocument {
    /// Typed value of a simple field.
    pub fn field_value(&self, node: NodeId, spec: &FieldSpec) -> FieldValue {
        spec.parse(self.document().get(node, spec.name).as_deref())
    }

    /// Lichttyp setzen und die nur für diesen Typ geschriebenen Attribute mit Standardwert ergänzen
    /// ([`light_type_attrs`]). Ein Undo-Schritt.
    pub fn set_light_type(&mut self, node: NodeId, kind: &str) -> Result<(), SceneError> {
        let mut edits = vec![Command::SetAttribute { node, name: "type".into(), value: Some(kind.to_string()) }];
        for name in light_type_attrs(kind) {
            if self.attr(node, name).is_none() {
                let spec = field(name).expect("light field");
                let value = spec.format(&spec.parse(None));
                edits.push(Command::SetAttribute { node, name: name.to_string(), value });
            }
        }
        self.execute_all(t!("Light type"), edits).map(|_| ())
    }

    /// Command that writes `value` (default → removes the attribute, like GE).
    pub fn field_command(&self, node: NodeId, spec: &FieldSpec, value: &FieldValue) -> Command {
        Command::SetAttribute { node, name: spec.name.to_string(), value: spec.format(value) }
    }

    /// GE's index path, e.g. `5>0|0|1`: index of the top-level ancestor among the `<Scene>` children, then the
    /// child indices from there down (scene nodes only). A top-level node is `5>`. [H] format as shown by GE.
    pub fn index_path(&self, node: NodeId) -> Option<String> {
        if !self.is_node(node) {
            return None;
        }
        let mut chain = vec![node];
        while let Some(p) = self.parent(*chain.last().expect("non-empty")) {
            chain.push(p);
        }
        chain.reverse();
        let top = chain[0];
        let root_idx = self.roots().iter().position(|&r| r == top)?;
        let mut parts = Vec::new();
        for w in chain.windows(2) {
            parts.push(self.children(w[0]).iter().position(|&c| c == w[1])?.to_string());
        }
        Some(format!("{root_idx}>{}", parts.join("|")))
    }

    /// Node for an index path (inverse of [`Self::index_path`]).
    pub fn node_by_index_path(&self, path: &str) -> Option<NodeId> {
        let (root, rest) = path.trim().split_once('>')?;
        self.node_by_relative_path(*self.roots().get(root.trim().parse::<usize>().ok()?)?, rest)
    }

    /// Combined values over the node and its ancestors (see [`Combined`]).
    pub fn combined_values(&self, node: NodeId) -> Combined {
        let mut c = Combined { clip_distance: DEFAULT_CLIP_DISTANCE, min_clip_distance: 0.0, object_mask: None };
        let mut cur = Some(node);
        while let Some(n) = cur {
            let d = self.document();
            if let Some(v) = d.get_raw(n, "clipDistance").and_then(|v| v.trim().parse::<f64>().ok()) {
                c.clip_distance = c.clip_distance.min(v);
            }
            if let Some(v) = d.get_raw(n, "minClipDistance").and_then(|v| v.trim().parse::<f64>().ok()) {
                c.min_clip_distance = c.min_clip_distance.max(v);
            }
            if let Some(v) = d.get_raw(n, "objectMask").and_then(parse_hex) {
                c.object_mask = Some(c.object_mask.map_or(v, |m| m & v));
            }
            cur = self.parent(n);
        }
        c
    }

    /// Rigid body type from the `static`/`dynamic`/`kinematic` flags (first set flag wins).
    pub fn rigid_body(&self, node: NodeId) -> RigidBody {
        rigid_body_of(self.document(), node)
    }

    /// Rigid body at all: a type flag or `compoundChild` (compound children carry no type flag in the Basegame,
    /// 284 of 284; their type follows the compound [H]). Controls GE's "Rigid Body" tab.
    pub fn is_rigid_body(&self, node: NodeId) -> bool {
        self.rigid_body(node) != RigidBody::None || self.document().get_raw(node, "compoundChild") == Some("true")
    }

    /// "Verbindungskind" as one undo step: on removes the type flags and `compound` (a child is never both),
    /// off makes the node a static rigid body again [H: GE behaviour].
    pub fn set_compound_child(&mut self, node: NodeId, on: bool) -> Result<(), SceneError> {
        let has = |k: &str| self.document().get_raw(node, k).is_some();
        let mut cmds = vec![Command::SetAttribute { node, name: "compoundChild".into(), value: on.then(|| "true".into()) }];
        if on {
            for k in ["static", "dynamic", "kinematic", "compound"] {
                if has(k) {
                    cmds.push(Command::SetAttribute { node, name: k.into(), value: None });
                }
            }
        } else if self.rigid_body(node) == RigidBody::None {
            cmds.push(Command::SetAttribute { node, name: "static".into(), value: Some("true".into()) });
        }
        self.execute_all(t!("Compound child"), cmds).map(|_| ())
    }

    /// Collision filter group and mask together (preset, bit dialog); defaults remove the attributes.
    pub fn set_collision_filter(&mut self, node: NodeId, group: u32, mask: u32) -> Result<(), SceneError> {
        let cmds: Vec<Command> = [("collisionFilterGroup", group), ("collisionFilterMask", mask)]
            .into_iter()
            .map(|(name, v)| {
                let spec = field(name).expect("filter field");
                self.field_command(node, spec, &FieldValue::Hex(v))
            })
            .filter(|c| match c {
                Command::SetAttribute { node, name, value } => self.attr(*node, name) != *value,
                _ => true,
            })
            .collect();
        if cmds.is_empty() {
            return Ok(());
        }
        self.execute_all(t!("Collision filter"), cmds).map(|_| ())
    }

    /// Volume and center of mass of the node's mesh in local space (scale applied), via the divergence theorem
    /// over all triangles. GE shows "Masse" = density × volume and "Schwerpunkt" [H: GE presumably uses the cooked
    /// convex hull for dynamic bodies; for closed meshes both agree]. `None` without mesh or for open/flat meshes.
    pub fn mesh_volume(&self, node: NodeId) -> Option<(f64, [f64; 3])> {
        self.mesh_volume_in(node, Mat4::from_scale(self.local_transform(node).scale))
    }

    /// [`mesh_volume`](Self::mesh_volume) with the mesh transformed by `m`.
    fn mesh_volume_in(&self, node: NodeId, m: Mat4) -> Option<(f64, [f64; 3])> {
        let mesh = self.mesh(node)?;
        let m = m.as_dmat4();
        let p = |i: u32| -> Option<[f64; 3]> {
            let v = mesh.positions.get(i as usize)?;
            Some(m.transform_point3(glam::DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64)).to_array())
        };
        let idx = mesh.indices.as_u32();
        let (mut vol, mut c) = (0.0f64, [0.0f64; 3]);
        for t in idx.chunks_exact(3) {
            let (a, b, d) = (p(t[0])?, p(t[1])?, p(t[2])?);
            let v6 = a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0]) + a[2] * (b[0] * d[1] - b[1] * d[0]);
            vol += v6;
            for k in 0..3 {
                c[k] += v6 * (a[k] + b[k] + d[k]);
            }
        }
        if vol.abs() < 1e-12 {
            return None;
        }
        let com = c.map(|x| x / (4.0 * vol));
        Some(((vol / 6.0).abs(), com))
    }

    /// Nodes with `compoundChild` that belong to the rigid body `node` (not those below another body with an own
    /// type), each with its matrix relative to `node`, the scale of `node` included.
    fn compound_children(&self, node: NodeId) -> Vec<(NodeId, Mat4)> {
        let mut out = Vec::new();
        let mut todo = vec![(node, Mat4::from_scale(self.local_transform(node).scale))];
        while let Some((parent, m)) = todo.pop() {
            for &c in self.children(parent).iter().rev() {
                if self.rigid_body(c) != RigidBody::None {
                    continue;
                }
                let m = m * self.local_matrix(c).unwrap_or(Mat4::IDENTITY);
                if self.document().get_raw(c, "compoundChild") == Some("true") {
                    out.push((c, m));
                }
                todo.push((c, m));
            }
        }
        out
    }

    /// "Masse" and "Schwerpunkt" (local) of a rigid body: density × volume, for a `compound` including its compound
    /// children (GE test T12). Children count with their own density [H]. `None` without any closed mesh.
    pub fn rigid_body_mass(&self, node: NodeId) -> Option<(f64, [f64; 3])> {
        let density = field("density").expect("field");
        let part = |n: NodeId, m: Mat4| {
            let (volume, center) = self.mesh_volume_in(n, m)?;
            let FieldValue::Num(density) = self.field_value(n, density) else { return None };
            Some((volume * density, center))
        };
        let own = part(node, Mat4::from_scale(self.local_transform(node).scale));
        if self.document().get_raw(node, "compound") != Some("true") {
            return own;
        }
        let children = self.compound_children(node).into_iter().filter_map(|(n, m)| part(n, m));
        let (mut mass, mut c) = (0.0, [0.0; 3]);
        for (m, center) in own.into_iter().chain(children) {
            mass += m;
            for k in 0..3 {
                c[k] += m * center[k];
            }
        }
        (mass > 0.0).then(|| (mass, c.map(|x| x / mass)))
    }

    /// Set the rigid body type as one undo step (other flags removed). A static body cannot be a compound: like GE
    /// (test T12) `compound` is removed and the compound children become static bodies of their own.
    pub fn set_rigid_body(&mut self, node: NodeId, rb: RigidBody) -> Result<(), SceneError> {
        let mut cmds: Vec<Command> = RigidBody::ALL
            .iter()
            .filter_map(|r| r.attr())
            .filter_map(|a| {
                let want = rb.attr() == Some(a);
                let has = self.document().get_raw(node, a).is_some();
                (want || has).then(|| Command::SetAttribute { node, name: a.into(), value: want.then(|| "true".into()) })
            })
            .chain((self.document().get_raw(node, "compoundChild").is_some() && rb == RigidBody::None).then(|| Command::SetAttribute {
                node,
                name: "compoundChild".into(),
                value: None,
            }))
            .collect();
        if rb == RigidBody::Static && self.document().get_raw(node, "compound") == Some("true") {
            cmds.push(Command::SetAttribute { node, name: "compound".into(), value: None });
            for (node, _) in self.compound_children(node) {
                cmds.push(Command::SetAttribute { node, name: "compoundChild".into(), value: None });
                cmds.push(Command::SetAttribute { node, name: "static".into(), value: Some("true".into()) });
            }
        }
        self.execute_all(t!("Rigid Body"), cmds).map(|_| ())
    }

    /// "Parent verwenden": node has no own visibility condition attribute [H].
    pub fn uses_parent_visibility_condition(&self, node: NodeId) -> bool {
        VISIBILITY_CONDITION_ATTRS.iter().all(|a| self.document().get_raw(node, a).is_none())
    }

    /// "Parent verwenden" einschalten: remove all own visibility condition attributes (one undo step).
    pub fn clear_visibility_condition(&mut self, node: NodeId) -> Result<(), SceneError> {
        let cmds: Vec<Command> = VISIBILITY_CONDITION_ATTRS
            .iter()
            .filter(|a| self.document().get_raw(node, a).is_some())
            .map(|a| Command::SetAttribute { node, name: (*a).into(), value: None })
            .collect();
        self.execute_all(t!("Visibility condition"), cmds).map(|_| ())
    }

    // ------------------------------------------------------------------ user attributes

    fn user_attributes_el(&self) -> Option<NodeId> {
        let d = self.document();
        d.find(d.root(), "UserAttributes")
    }

    /// `nodeId` → `<UserAttribute>` element.
    pub(crate) fn user_attribute_index(&self) -> HashMap<u32, NodeId> {
        let d = self.document();
        let mut out = HashMap::new();
        for c in self.user_attributes_el().into_iter().flat_map(|ua| d.children(ua)).filter(|&c| d.tag(c) == "UserAttribute") {
            if let Some(id) = user_attribute_node_id(d, c) {
                out.entry(id).or_insert(c);
            }
        }
        out
    }

    /// `<UserAttribute nodeId=…>` element of a scene node.
    pub fn user_attribute_element(&self, node: NodeId) -> Option<NodeId> {
        let id = self.node_id_attr(node)?;
        let d = self.document();
        d.children(self.user_attributes_el()?).find(|&c| d.tag(c) == "UserAttribute" && user_attribute_node_id(d, c) == Some(id))
    }

    /// [`user_attributes`](Self::user_attributes) of many nodes.
    pub fn user_attributes_of(&self, nodes: &[NodeId]) -> Vec<Vec<UserAttr>> {
        if let [node] = nodes {
            return vec![self.user_attributes(*node)];
        }
        let index = self.user_attribute_index();
        nodes.iter().map(|&n| self.user_attributes_in(&index, n)).collect()
    }

    pub(crate) fn user_attributes_in(&self, index: &HashMap<u32, NodeId>, node: NodeId) -> Vec<UserAttr> {
        let el = self.node_id_attr(node).and_then(|id| index.get(&id));
        el.map_or_else(Vec::new, |&el| self.read_user_attributes(el))
    }

    /// User attributes of a scene node in document order.
    pub fn user_attributes(&self, node: NodeId) -> Vec<UserAttr> {
        self.user_attribute_element(node).map_or_else(Vec::new, |el| self.read_user_attributes(el))
    }

    fn read_user_attributes(&self, el: NodeId) -> Vec<UserAttr> {
        let d = self.document();
        d.children(el)
            .filter(|&c| d.tag(c) == "Attribute")
            .map(|c| UserAttr {
                element: c,
                name: self.attr(c, "name").unwrap_or_default(),
                kind: self.attr(c, "type").unwrap_or_default(),
                value: self.attr(c, "value").unwrap_or_default(),
            })
            .collect()
    }

    /// Add or change a user attribute (one undo step), see [`edit_user_attributes`](Self::edit_user_attributes).
    pub fn set_user_attribute(&mut self, node: NodeId, name: &str, kind: &str, value: &str) -> Result<(), SceneError> {
        self.edit_user_attributes(t!("User attribute"), &[UserAttrEdit { node, name: name.into(), value: Some((kind.into(), value.into())) }])
    }

    /// Remove a user attribute (and the then empty `<UserAttribute>`), one undo step.
    pub fn remove_user_attribute(&mut self, node: NodeId, name: &str) -> Result<(), SceneError> {
        self.edit_user_attributes(t!("Remove user attribute"), &[UserAttrEdit { node, name: name.into(), value: None }])
    }

    /// Add, change and remove user attributes of any number of nodes in one edit. Creates `<UserAttributes>` (end of the
    /// file) and `<UserAttribute>` (sorted by nodeId) where needed; new attributes are inserted alphabetically [H: order
    /// as in mapUS]. A `<UserAttribute>` left empty is removed.
    pub fn edit_user_attributes(&mut self, label: &str, edits: &[UserAttrEdit]) -> Result<(), SceneError> {
        let index = self.user_attribute_index();
        // per node, sorted by nodeId
        let mut nodes: BTreeMap<u32, (Option<NodeId>, Vec<&UserAttrEdit>)> = BTreeMap::new();
        let mut set = Vec::new();
        let mut structural = false;
        for e in edits {
            if self.kind(e.node) == NodeKind::ReferenceNode {
                return Err(SceneError::Invalid(t!("User attributes of a reference are locked").into()));
            }
            if e.name.trim().is_empty() {
                return Err(SceneError::Invalid(t!("empty user attribute name").into()));
            }
            let id = self.node_id_attr(e.node).ok_or_else(|| SceneError::Invalid(t!("node has no nodeId").into()))?;
            let element = index.get(&id).copied();
            let old = element.and_then(|el| find_user_attribute(self.document(), el, &e.name));
            match (old, &e.value) {
                (Some(node), Some((kind, value))) => {
                    for (name, value) in [("type", kind), ("value", value)] {
                        set.push(Command::SetAttribute { node, name: name.into(), value: Some(value.clone()) });
                    }
                }
                (None, None) => return Err(SceneError::Invalid(t!("no user attribute {:?}", e.name))),
                _ => structural = true,
            }
            nodes.entry(id).or_insert((element, Vec::new())).1.push(e);
        }
        if !structural {
            return self.execute_all(label, set).map(|_| ());
        }

        let d = self.document();
        let container = self.user_attributes_el();
        let mut slots = Vec::new();
        history::parent_slots(d, container.unwrap_or(d.root()), &mut slots);
        for el in nodes.values().filter_map(|n| n.0) {
            history::subtree_slots(d, el, &mut slots);
        }
        // For every place the largest nodeId up to there: new entries go before the first larger one.
        let mut largest: Vec<u32> = container.map_or_else(Vec::new, |ua| {
            d.children(ua).filter(|&c| d.tag(c) == "UserAttribute").map(|c| user_attribute_node_id(d, c).unwrap_or(u32::MAX)).collect()
        });
        for i in 1..largest.len() {
            largest[i] = largest[i].max(largest[i - 1]);
        }
        self.edit_structure(label, slots, |d| {
            let container = match container {
                Some(ua) => ua,
                None => {
                    let ua = d.create_element("UserAttributes");
                    d.append_child(d.root(), ua)?;
                    ua
                }
            };
            let mut places: BTreeMap<usize, Vec<NodeId>> = BTreeMap::new();
            for (id, (element, _)) in nodes.iter_mut().filter(|(_, n)| n.0.is_none()) {
                let el = d.create_element_with("UserAttribute", &[("nodeId", &id.to_string())]);
                places.entry(largest.partition_point(|l| l < id)).or_default().push(el);
                *element = Some(el);
            }
            for (at, new) in places.iter().rev() {
                d.insert_children(container, *at, new)?;
            }
            let mut removed = Vec::new();
            for (element, edits) in nodes.values() {
                let el = element.expect("created above");
                let mut gone = Vec::new();
                for e in edits {
                    let old = find_user_attribute(d, el, &e.name).filter(|a| !gone.contains(a));
                    match (old, &e.value) {
                        (Some(a), Some((kind, value))) => {
                            d.set(a, "type", kind);
                            d.set(a, "value", value);
                        }
                        (Some(a), None) => gone.push(a),
                        (None, Some((kind, value))) => {
                            let at = d.children(el).take_while(|&c| d.get(c, "name").is_some_and(|n| *n < *e.name)).count();
                            let a = d.create_element_with("Attribute", &[("name", &e.name), ("type", kind), ("value", value)]);
                            d.insert_child(el, at, a)?;
                        }
                        (None, None) => {}
                    }
                }
                if d.children(el).all(|c| gone.contains(&c)) {
                    removed.push(el);
                } else {
                    removed.extend(gone);
                }
            }
            d.remove_elements(&removed)?;
            Ok(())
        })
    }
}
