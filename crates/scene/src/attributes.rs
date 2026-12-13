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

use crate::command::Command;
use crate::document::MapDocument;
use crate::graph::NodeKind;
use crate::math::fmt_g;
use crate::{NodeId, SceneError};

/// Tab of GE's attribute panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Transform,
    /// "Form" (shape).
    Shape,
    /// "Licht" (only for `<Light>`, replaces "Form").
    Light,
    /// "Sichtbarkeit Bedingungen".
    Visibility,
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
}

impl Applies {
    pub fn matches(self, kind: NodeKind) -> bool {
        match self {
            Applies::Any => true,
            Applies::Shape => kind == NodeKind::Shape,
            Applies::Group => matches!(kind, NodeKind::Shape | NodeKind::TransformGroup),
            Applies::Light => kind == NodeKind::Light,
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

const fn light_num(default: f64) -> FieldKind {
    FieldKind::NumAlways { default, int: false }
}

/// `type` of `<Light>` (GE 10.0.14 knows `ambient` too, `editor.exe` strings).
pub const LIGHT_TYPES: &[&str] = &["point", "spot", "directional", "ambient"];
/// Choices of "Shadow Map Auflösung".
pub const SHADOW_MAP_RESOLUTIONS: &[&str] = &["128", "256", "512", "1024", "2048", "4096"];

/// Default `clipDistance` (GE shows 1000000 without attribute, T6).
pub const DEFAULT_CLIP_DISTANCE: f64 = 1_000_000.0;

/// Simple fields in panel order. Composite fields (rigid body, visibility, transform) are handled separately.
pub const FIELDS: &[FieldSpec] = &[
    // ---- Transform
    f("lockedgroup", "Gesperrte Gruppe", Tab::Transform, b(false), Applies::Any, true),
    f("clipDistance", "Clipdistanz", Tab::Transform, FieldKind::Num { default: Some(DEFAULT_CLIP_DISTANCE), int: false }, Applies::Any, true),
    f("minClipDistance", "Min Clip Distanz", Tab::Transform, FieldKind::Num { default: Some(0.0), int: false }, Applies::Any, false),
    f("objectMask", "Objekt Maske (Hex)", Tab::Transform, FieldKind::Hex, Applies::Any, false),
    f("debugMarkerType", "Marker Typ", Tab::Transform, FieldKind::Text, Applies::Any, false),
    f("debugMarkerColor", "Marker Farbe", Tab::Transform, FieldKind::Text, Applies::Any, false),
    f("lodDistance", "LOD", Tab::Transform, FieldKind::Text, Applies::Group, true),
    f("joint", "Joint", Tab::Transform, b(false), Applies::Group, true),
    // ---- Form
    f("castsShadows", "Cast Shadowmap", Tab::Shape, FieldKind::Bool { default: false, always: true }, Applies::Shape, true),
    f("receiveShadows", "Schattenwurf empfangen", Tab::Shape, FieldKind::Bool { default: false, always: true }, Applies::Shape, true),
    f("nonRenderable", "Nicht darstellbar", Tab::Shape, b(false), Applies::Shape, true),
    f("distanceBlending", "Abstandsübergang", Tab::Shape, b(true), Applies::Shape, true),
    f("renderedInViewports", "In Ansichtsfenstern gerendert", Tab::Shape, b(true), Applies::Shape, true),
    f("occluder", "Occluder Mesh", Tab::Shape, b(false), Applies::Shape, true),
    f("terrainDecal", "Terrain-Decal", Tab::Shape, b(false), Applies::Shape, true),
    f("doubleSided", "Doppelseitig", Tab::Shape, b(false), Applies::Shape, true),
    f("materialHolder", "Material Halter", Tab::Shape, b(false), Applies::Shape, true),
    f("buildNavMeshMask", "Build Nav Mesh Mask (Hex)", Tab::Shape, FieldKind::Hex, Applies::Shape, false),
    f("decalLayer", "Decal Ebene", Tab::Shape, FieldKind::Num { default: Some(0.0), int: true }, Applies::Shape, false),
    // ---- Sichtbarkeit Bedingungen
    f("minuteOfDayStart", "Minute des Tages (Start)", Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("minuteOfDayEnd", "Minute des Tages (Ende)", Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("dayOfYearStart", "Tag des Jahres (Start)", Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("dayOfYearEnd", "Tag des Jahres (Ende)", Tab::Visibility, FieldKind::Num { default: None, int: true }, Applies::Any, true),
    f("weatherRequiredMask", "Wetter benötigte Maske (Hex)", Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("weatherPreventMask", "Wetter verhinderte Maske (Hex)", Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("viewerSpacialityRequiredMask", "Viewer Spaciality Required Mask (Hex)", Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("viewerSpacialityPreventMask", "Viewer Spaciality Prevent Mask (Hex)", Tab::Visibility, FieldKind::Hex, Applies::Any, true),
    f("renderInvisible", "Unsichtbar darstellen", Tab::Visibility, b(false), Applies::Any, true),
    f("visibleShaderParameter", "Sichtbare Shader Parameter", Tab::Visibility, FieldKind::Num { default: None, int: false }, Applies::Any, false),
    // ---- Licht (Namen: mapUS, Basegame, editor.exe; Standardwerte: GE 10.0.14 „Erstellen → Licht“, samples/lichter.i3d)
    f("type", "Typ", Tab::Light, FieldKind::Choice { options: LIGHT_TYPES, default: "point" }, Applies::Light, true),
    f("emitDiffuse", "Diffuse", Tab::Light, FieldKind::Bool { default: true, always: true }, Applies::Light, true),
    f("emitSpecular", "Specular", Tab::Light, FieldKind::Bool { default: true, always: true }, Applies::Light, true),
    f("scattering", "Lichtstreuung", Tab::Light, b(false), Applies::Light, true),
    f("scatteringIntensity", "Intensität der Streuung", Tab::Light, light_num(1.0), Applies::Light, false),
    f("scatteringConeAngle", "Winkel des Streukegels", Tab::Light, light_num(0.0), Applies::Light, false),
    f("range", "Reichweite", Tab::Light, light_num(500.0), Applies::Light, true),
    f("color", "Farbe", Tab::Light, FieldKind::Color { default: [1.0, 1.0, 1.0] }, Applies::Light, true),
    f("coneAngle", "Kegelwinkel", Tab::Light, light_num(60.0), Applies::Light, true),
    f("iesProfileFileId", "IES Profil (Datei-ID)", Tab::Light, FieldKind::Num { default: None, int: true }, Applies::Light, false),
    f("dropOff", "Abfallen", Tab::Light, light_num(5.0), Applies::Light, true),
    f("castShadowMap", "Cast Shadow Map", Tab::Light, b(false), Applies::Light, true),
    f("depthMapBias", "Schattenkarte Bias", Tab::Light, light_num(0.0012), Applies::Light, true),
    f("depthMapSlopeScaleBias", "Shadow Map Slope Scale Bias", Tab::Light, light_num(2.0), Applies::Light, true),
    f("depthMapSlopeClamp", "Shadow Map Slope Clamp", Tab::Light, light_num(0.0005), Applies::Light, true),
    f("depthMapResolution", "Shadow Map Auflösung", Tab::Light, FieldKind::Choice { options: SHADOW_MAP_RESOLUTIONS, default: "1024" }, Applies::Light, true),
    f("shadowFarDistance", "Schatten Fernabstand", Tab::Light, light_num(1000.0), Applies::Light, true),
    f("shadowExtrusionDistance", "Schattenextrusionsabstand", Tab::Light, light_num(200.0), Applies::Light, true),
    f("numShadowMapSplits", "Shadow Map Num Splits", Tab::Light, FieldKind::NumAlways { default: 1.0, int: true }, Applies::Light, true),
    f("shadowMapSplitDistancesParameter", "Auto Split Distance Parameter", Tab::Light, light_num(0.9), Applies::Light, true),
    f("lastShadowMapSplitBboxMin", "Fixed Bbox Min (x,y,z)", Tab::Light, FieldKind::Text, Applies::Light, true),
    f("lastShadowMapSplitBboxMax", "Fixed Bbox Max (x,y,z)", Tab::Light, FieldKind::Text, Applies::Light, true),
    f("softShadowsLightSize", "Weiche Schatten Licht Größe", Tab::Light, light_num(0.5), Applies::Light, true),
    f("softShadowsLightDistance", "Weiche Schatten Lichtabstand", Tab::Light, light_num(15.0), Applies::Light, true),
    f("softShadowsDepthBiasFactor", "Weiche Schatten Tiefenverzerrungsfaktor", Tab::Light, light_num(1.0), Applies::Light, true),
    f("softShadowsMaxPenumbraSize", "Weiche Schatten Maximale Größe des Halbschattens", Tab::Light, light_num(0.5), Applies::Light, true),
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
    FIELDS.iter().find(|f| f.name == name)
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigidBody {
    None,
    Static,
    Dynamic,
    Kinematic,
}

impl RigidBody {
    pub const ALL: [RigidBody; 4] = [RigidBody::None, RigidBody::Static, RigidBody::Dynamic, RigidBody::Kinematic];

    pub fn label(self) -> &'static str {
        match self {
            RigidBody::None => "Keiner",
            RigidBody::Static => "Statisch",
            RigidBody::Dynamic => "Dynamisch",
            RigidBody::Kinematic => "Kinematisch",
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
        self.execute_all("Lichttyp", edits).map(|_| ())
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
        let mut n = *self.roots().get(root.trim().parse::<usize>().ok()?)?;
        for p in rest.split('|').filter(|p| !p.trim().is_empty()) {
            n = *self.children(n).get(p.trim().parse::<usize>().ok()?)?;
        }
        Some(n)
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
        let t = |k: &str| self.document().get_raw(node, k) == Some("true");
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

    /// Set the rigid body type as one undo step (other flags removed).
    pub fn set_rigid_body(&mut self, node: NodeId, rb: RigidBody) -> Result<(), SceneError> {
        let cmds: Vec<Command> = RigidBody::ALL
            .iter()
            .filter_map(|r| r.attr())
            .filter_map(|a| {
                let want = rb.attr() == Some(a);
                let has = self.document().get_raw(node, a).is_some();
                (want || has).then(|| Command::SetAttribute { node, name: a.into(), value: want.then(|| "true".into()) })
            })
            .collect();
        self.execute_all("Rigid Body", cmds).map(|_| ())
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
        self.execute_all("Sichtbarkeitsbedingung", cmds).map(|_| ())
    }

    // ------------------------------------------------------------------ user attributes

    fn user_attributes_el(&self) -> Option<NodeId> {
        let d = self.document();
        d.find(d.root(), "UserAttributes")
    }

    /// `<UserAttribute nodeId=…>` element of a scene node.
    pub fn user_attribute_element(&self, node: NodeId) -> Option<NodeId> {
        let id = self.node_id_attr(node)?.to_string();
        let d = self.document();
        let ua = self.user_attributes_el()?;
        d.children(ua).find(|&c| d.tag(c) == "UserAttribute" && d.get_raw(c, "nodeId") == Some(id.as_str()))
    }

    /// User attributes of a scene node in document order.
    pub fn user_attributes(&self, node: NodeId) -> Vec<UserAttr> {
        let Some(el) = self.user_attribute_element(node) else { return Vec::new() };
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

    /// Add or change a user attribute (one undo step). Creates `<UserAttributes>` (end of the file) and the
    /// node's `<UserAttribute>` (sorted by nodeId) if needed; new attributes are inserted alphabetically [H: order
    /// as in mapUS].
    pub fn set_user_attribute(&mut self, node: NodeId, name: &str, kind: &str, value: &str) -> Result<(), SceneError> {
        if name.trim().is_empty() {
            return Err(SceneError::Invalid("empty user attribute name".into()));
        }
        let nid = self.node_id_attr(node).ok_or_else(|| SceneError::Invalid("node has no nodeId".into()))?;
        if let Some(a) = self.user_attributes(node).into_iter().find(|a| a.name == name) {
            return self
                .execute_all(
                    "Benutzerattribut",
                    [
                        Command::SetAttribute { node: a.element, name: "type".into(), value: Some(kind.into()) },
                        Command::SetAttribute { node: a.element, name: "value".into(), value: Some(value.into()) },
                    ],
                )
                .map(|_| ());
        }
        let outer = !self.in_transaction();
        if outer {
            self.begin_transaction("Benutzerattribut");
        }
        let r = (|| {
            let root = self.document().root();
            let ua = match self.user_attributes_el() {
                Some(u) => u,
                None => self
                    .execute(Command::CreateNode { parent: Some(root), index: None, tag: "UserAttributes".into(), attrs: Vec::new() })?
                    .created
                    .expect("created"),
            };
            let el = match self.user_attribute_element(node) {
                Some(e) => e,
                None => {
                    let d = self.document();
                    let at = d
                        .children(ua)
                        .filter(|&c| d.tag(c) == "UserAttribute")
                        .take_while(|&c| d.get_raw(c, "nodeId").and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v < nid))
                        .count();
                    self.execute(Command::CreateNode {
                        parent: Some(ua),
                        index: Some(at),
                        tag: "UserAttribute".into(),
                        attrs: vec![("nodeId".into(), nid.to_string())],
                    })?
                    .created
                    .expect("created")
                }
            };
            let at = self.user_attributes(node).iter().take_while(|a| a.name.as_str() < name).count();
            self.execute(Command::CreateNode {
                parent: Some(el),
                index: Some(at),
                tag: "Attribute".into(),
                attrs: vec![("name".into(), name.into()), ("type".into(), kind.into()), ("value".into(), value.into())],
            })?;
            Ok(())
        })();
        if outer {
            match &r {
                Ok(()) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        r
    }

    /// Remove a user attribute (and the then empty `<UserAttribute>`), one undo step.
    pub fn remove_user_attribute(&mut self, node: NodeId, name: &str) -> Result<(), SceneError> {
        let attrs = self.user_attributes(node);
        let Some(a) = attrs.iter().find(|a| a.name == name) else {
            return Err(SceneError::Invalid(format!("no user attribute {name:?}")));
        };
        let target = if attrs.len() == 1 { self.user_attribute_element(node).expect("exists") } else { a.element };
        self.execute_all("Benutzerattribut entfernen", [Command::DeleteNode { node: target }]).map(|_| ())
    }
}
