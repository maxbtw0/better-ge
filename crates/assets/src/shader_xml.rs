//! GIANTS-Shader-XMLs (`$data/shaders/*.xml`, Wurzel `<CustomShader version="5">`) lesen und Materialien
//! dagegen auflösen.
//!
//! Aufbau (siehe `docs/format/shaders.md`): `<Groups>` (Name → Präprozessor-Define), `<Parameters>` (Name, Typ
//! `float`…`float4`, Gruppe, Default/Min/Max, optional Array mit `<Default index>`), `<Textures>` (Custom-Maps mit
//! Gruppe, Typ, Farbprofil, Default-Datei), `<UvUsages>`, `<VertexAttributes>`, `<Variations>` (Name → Liste von
//! Gruppen, optional eigene UvUsages) und `<LodLevel>` mit `<CodeInjections>` (HLSL-artiger Code an benannten
//! Stellen des GIANTS-Basisshaders). Die Gruppe `base` ist implizit immer aktiv.
//!
//! Das Modell ist verlustarm: alle Attribute bleiben als Liste erhalten, unbekannte Elemente werden roh (XML-Text)
//! aufgehoben, Code-Blöcke als Text. Die Datei selbst wird nie geschrieben.
//!
//! [`resolve`] kombiniert ein Material (`customShaderVariation`, `<CustomParameter>`, `<Custommap>`) mit der XML
//! zu effektiven Parameterwerten und Custom-Maps; [`ShaderFamily`] ordnet den Shader einer Darstellungsfamilie des
//! Editor-Renderers zu.

use std::path::Path;

use i3dxml::{Document, NodeId};

/// Fehler beim Lesen einer Shader-XML.
#[derive(Debug, thiserror::Error)]
pub enum ShaderXmlError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("XML: {0}")]
    Xml(String),
    #[error("{}", t!("no <CustomShader> (root is <{}>)", .0))]
    NotAShader(String),
}

/// `<Group name define>`.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderGroup {
    pub name: String,
    pub define: String,
}

/// Datentyp eines Parameters (`type`).
#[derive(Clone, Debug, PartialEq)]
pub enum ParamType {
    /// `float`/`float1`…`float4`: Anzahl Komponenten.
    Float(u8),
    /// Unbekannter Typ (roh).
    Other(String),
}

impl ParamType {
    pub fn parse(s: &str) -> ParamType {
        match s.trim() {
            "float" | "float1" => ParamType::Float(1),
            "float2" => ParamType::Float(2),
            "float3" => ParamType::Float(3),
            "float4" => ParamType::Float(4),
            o => ParamType::Other(o.to_string()),
        }
    }

    /// Anzahl der Komponenten (unbekannt → 4).
    pub fn components(&self) -> usize {
        match self {
            ParamType::Float(n) => *n as usize,
            ParamType::Other(_) => 4,
        }
    }

    pub fn name(&self) -> String {
        match self {
            ParamType::Float(1) => "float".into(),
            ParamType::Float(n) => format!("float{n}"),
            ParamType::Other(s) => s.clone(),
        }
    }
}

/// `<Parameter>`.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderParameter {
    pub name: String,
    /// `target` (Variable im Shader-Code, in allen Basegame-Shadern = `name`).
    pub target: String,
    pub kind: ParamType,
    pub group: String,
    /// `defaultValue` roh (kann mehr Komponenten haben als der Typ, z. B. `float2` mit `"8 8 0 0"`).
    pub default_value: Option<String>,
    pub min_value: Option<String>,
    pub max_value: Option<String>,
    pub description: Option<String>,
    /// `arraySize` (Array-Parameter, Defaults dann in `array_defaults`).
    pub array_size: Option<u32>,
    /// `<Default index="i">wert</Default>`.
    pub array_defaults: Vec<(u32, String)>,
    /// `template` (Verweis auf `<ParameterTemplate id>`).
    pub template: Option<String>,
    /// `perShapeInstance="true"`.
    pub per_shape_instance: bool,
    /// Alle Attribute in Dateireihenfolge (verlustarm).
    pub attributes: Vec<(String, String)>,
}

impl ShaderParameter {
    /// Default als Zahlen, auf die Komponentenzahl des Typs gekürzt (fehlende = 0).
    pub fn default_floats(&self) -> Vec<f32> {
        let mut v = self.default_value.as_deref().map(parse_floats).unwrap_or_default();
        v.resize(self.kind.components(), 0.0);
        v
    }
}

/// `<Texture>` in `<Textures>` (Custom-Map des Shaders).
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderTexture {
    pub name: String,
    /// Gruppe (fehlt bei einigen Shadern → `base`).
    pub group: String,
    /// `type` (`2dArray`, `buffer`, `cube`, `2d_uint`; fehlt = 2D).
    pub kind: Option<String>,
    /// `defaultColorProfile` (`sRGB`/`linearRGB`).
    pub color_profile: Option<String>,
    /// `defaultFilename` (z. B. `$data/shared/default_alpha.png`).
    pub default_filename: Option<String>,
    pub description: Option<String>,
    pub attributes: Vec<(String, String)>,
}

impl ShaderTexture {
    /// Farbtextur (`sRGB`), sonst Daten (linear).
    pub fn is_srgb(&self) -> bool {
        self.color_profile.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("srgb"))
    }
}

/// `<UvUsage textureName uvType uvScale>`.
#[derive(Clone, Debug, PartialEq)]
pub struct UvUsage {
    pub texture_name: String,
    /// `uv0`…`uv2`, `custom`, `worldspace`.
    pub uv_type: String,
    pub uv_scale: Option<String>,
}

/// `<VertexAttribute name group>` bzw. `<IgnoredVertexAttribute>`.
#[derive(Clone, Debug, PartialEq)]
pub struct VertexAttribute {
    pub name: String,
    pub group: Option<String>,
    pub ignored: bool,
}

/// `<Variation name groups>`.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderVariation {
    pub name: String,
    /// Aktive Gruppen (Leerzeichen-getrennt, meist mit `base`).
    pub groups: Vec<String>,
    pub description: Option<String>,
    pub uv_usages: Vec<UvUsage>,
    /// Code-Text im Element (CDATA, z. B. `#define ALPHA_MAP` in vertexPaintShader), Präprozessor vor `CONFIG_DEFINES`.
    pub code: Option<String>,
}

/// `<CodeInjection position>` mit dem Code (CDATA-Inhalt bzw. Text).
#[derive(Clone, Debug, PartialEq)]
pub struct CodeInjection {
    pub position: String,
    pub code: String,
}

/// `<LodLevel startDistance …>`.
#[derive(Clone, Debug, PartialEq)]
pub struct LodLevel {
    pub start_distance: Option<f32>,
    /// `alphaForceMode` (`use`/`ignore`).
    pub alpha_force_mode: Option<String>,
    pub attributes: Vec<(String, String)>,
    pub code_injections: Vec<CodeInjection>,
}

impl LodLevel {
    pub fn injection(&self, position: &str) -> Option<&str> {
        self.code_injections.iter().find(|c| c.position == position).map(|c| c.code.as_str())
    }
}

/// `<ParameterTemplate id filename>`.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterTemplate {
    pub id: String,
    pub filename: String,
}

/// Eine geparste Shader-XML.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShaderXml {
    /// Attribute von `<CustomShader>` (`version`, `description`, `shaderType`, …).
    pub attributes: Vec<(String, String)>,
    pub groups: Vec<ShaderGroup>,
    pub parameter_templates: Vec<ParameterTemplate>,
    pub parameters: Vec<ShaderParameter>,
    pub textures: Vec<ShaderTexture>,
    pub uv_usages: Vec<UvUsage>,
    pub vertex_attributes: Vec<VertexAttribute>,
    pub variations: Vec<ShaderVariation>,
    pub lod_levels: Vec<LodLevel>,
    /// Unbekannte Elemente (roh, mit Pfad des Elternelements), z. B. `("CustomShader", "<Foo …/>")`.
    pub unknown: Vec<(String, String)>,
}

fn attrs(doc: &Document, n: NodeId) -> Vec<(String, String)> {
    doc.attrs(n).map(|(k, _)| (k.to_string(), doc.get(n, k).map(|v| v.into_owned()).unwrap_or_default())).collect()
}

fn get(doc: &Document, n: NodeId, name: &str) -> Option<String> {
    doc.get(n, name).map(|v| v.into_owned())
}

/// Text-/CDATA-Inhalt eines Elements (CDATA-Markierungen entfernt, Ränder getrimmt).
fn inner_text(doc: &Document, n: NodeId) -> String {
    let mut out = String::new();
    for &c in doc.child_nodes(n) {
        let Some(mut t) = doc.text(c) else { continue };
        // Ein Textknoten kann Leerraum, Kommentare und CDATA-Abschnitte enthalten.
        while !t.is_empty() {
            if let Some(rest) = t.strip_prefix("<![CDATA[") {
                let end = rest.find("]]>").unwrap_or(rest.len());
                out.push_str(&rest[..end]);
                t = rest.get(end + 3..).unwrap_or("");
            } else if let Some(rest) = t.strip_prefix("<!--") {
                t = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            } else {
                let end = [t.find("<![CDATA["), t.find("<!--")].into_iter().flatten().min().unwrap_or(t.len());
                out.push_str(&i3dxml::unescape(&t[..end]));
                t = &t[end..];
            }
        }
    }
    out.trim_start_matches(['\r', '\n']).trim_end().to_string()
}

/// Rohes XML eines Elements (für unbekannte Teile).
fn raw_xml(doc: &Document, n: NodeId) -> String {
    let mut s = format!("<{}", doc.tag(n));
    for (k, v) in doc.attrs(n) {
        s.push_str(&format!(" {k}=\"{v}\""));
    }
    let kids: Vec<NodeId> = doc.child_nodes(n).to_vec();
    if kids.is_empty() {
        s.push_str("/>");
        return s;
    }
    s.push('>');
    for c in kids {
        match doc.text(c) {
            Some(t) => s.push_str(t),
            None if doc.is_element(c) => s.push_str(&raw_xml(doc, c)),
            None => {}
        }
    }
    s.push_str(&format!("</{}>", doc.tag(n)));
    s
}

fn uv_usages(doc: &Document, n: NodeId) -> Vec<UvUsage> {
    doc.children(n)
        .filter(|&c| doc.tag(c) == "UvUsage")
        .map(|c| UvUsage {
            texture_name: get(doc, c, "textureName").unwrap_or_default(),
            uv_type: get(doc, c, "uvType").unwrap_or_default(),
            uv_scale: get(doc, c, "uvScale"),
        })
        .collect()
}

/// Zahlenliste aus einem Attributwert (Leerzeichen-getrennt; Unlesbares wird übersprungen).
pub fn parse_floats(s: &str) -> Vec<f32> {
    s.split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect()
}

/// Bytes → Text: UTF-8 (BOM entfernt), sonst iso-8859-1.
pub fn decode_text(bytes: &[u8]) -> String {
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

impl ShaderXml {
    pub fn load(path: &Path) -> Result<ShaderXml, ShaderXmlError> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<ShaderXml, ShaderXmlError> {
        Self::parse(&decode_text(bytes))
    }

    pub fn parse(text: &str) -> Result<ShaderXml, ShaderXmlError> {
        let doc = Document::parse(text).map_err(|e| ShaderXmlError::Xml(e.to_string()))?;
        let root = doc.root();
        if !doc.is_element(root) || doc.tag(root) != "CustomShader" {
            let tag = if doc.is_element(root) { doc.tag(root).to_string() } else { String::new() };
            return Err(ShaderXmlError::NotAShader(tag));
        }
        let mut s = ShaderXml { attributes: attrs(&doc, root), ..Default::default() };
        for sec in doc.children(root) {
            match doc.tag(sec) {
                "Groups" => {
                    for g in doc.children(sec).filter(|&g| doc.tag(g) == "Group") {
                        s.groups.push(ShaderGroup { name: get(&doc, g, "name").unwrap_or_default(), define: get(&doc, g, "define").unwrap_or_default() });
                    }
                }
                "ParameterTemplates" => {
                    for t in doc.children(sec).filter(|&t| doc.tag(t) == "ParameterTemplate") {
                        s.parameter_templates.push(ParameterTemplate { id: get(&doc, t, "id").unwrap_or_default(), filename: get(&doc, t, "filename").unwrap_or_default() });
                    }
                }
                "Parameters" => {
                    for p in doc.children(sec) {
                        if doc.tag(p) != "Parameter" {
                            s.unknown.push(("Parameters".into(), raw_xml(&doc, p)));
                            continue;
                        }
                        let name = get(&doc, p, "name").unwrap_or_default();
                        s.parameters.push(ShaderParameter {
                            target: get(&doc, p, "target").unwrap_or_else(|| name.clone()),
                            name,
                            kind: ParamType::parse(&get(&doc, p, "type").unwrap_or_default()),
                            group: get(&doc, p, "group").unwrap_or_else(|| "base".into()),
                            default_value: get(&doc, p, "defaultValue"),
                            min_value: get(&doc, p, "minValue"),
                            max_value: get(&doc, p, "maxValue"),
                            description: get(&doc, p, "description"),
                            array_size: get(&doc, p, "arraySize").and_then(|v| v.trim().parse().ok()),
                            array_defaults: doc
                                .children(p)
                                .filter(|&d| doc.tag(d) == "Default")
                                .map(|d| (get(&doc, d, "index").and_then(|v| v.trim().parse().ok()).unwrap_or(0), inner_text(&doc, d).trim().to_string()))
                                .collect(),
                            template: get(&doc, p, "template"),
                            per_shape_instance: doc.get_raw(p, "perShapeInstance") == Some("true"),
                            attributes: attrs(&doc, p),
                        });
                    }
                }
                "Textures" => {
                    for t in doc.children(sec) {
                        if doc.tag(t) != "Texture" {
                            s.unknown.push(("Textures".into(), raw_xml(&doc, t)));
                            continue;
                        }
                        s.textures.push(ShaderTexture {
                            name: get(&doc, t, "name").unwrap_or_default(),
                            group: get(&doc, t, "group").unwrap_or_else(|| "base".into()),
                            kind: get(&doc, t, "type"),
                            color_profile: get(&doc, t, "defaultColorProfile"),
                            default_filename: get(&doc, t, "defaultFilename"),
                            description: get(&doc, t, "description"),
                            attributes: attrs(&doc, t),
                        });
                    }
                }
                "UvUsages" => s.uv_usages = uv_usages(&doc, sec),
                "VertexAttributes" => {
                    for v in doc.children(sec) {
                        let ignored = match doc.tag(v) {
                            "VertexAttribute" => false,
                            "IgnoredVertexAttribute" => true,
                            _ => {
                                s.unknown.push(("VertexAttributes".into(), raw_xml(&doc, v)));
                                continue;
                            }
                        };
                        s.vertex_attributes.push(VertexAttribute { name: get(&doc, v, "name").unwrap_or_default(), group: get(&doc, v, "group"), ignored });
                    }
                }
                "Variations" => {
                    for v in doc.children(sec).filter(|&v| doc.tag(v) == "Variation") {
                        s.variations.push(ShaderVariation {
                            name: get(&doc, v, "name").unwrap_or_default(),
                            groups: get(&doc, v, "groups").unwrap_or_default().split_ascii_whitespace().map(str::to_string).collect(),
                            description: get(&doc, v, "description"),
                            uv_usages: doc.find(v, "UvUsages").map(|u| uv_usages(&doc, u)).unwrap_or_default(),
                            code: Some(inner_text(&doc, v)).filter(|c| !c.trim().is_empty()),
                        });
                    }
                }
                "LodLevel" => {
                    let code_injections = doc
                        .find(sec, "CodeInjections")
                        .map(|ci| {
                            doc.children(ci)
                                .filter(|&c| doc.tag(c) == "CodeInjection")
                                .map(|c| CodeInjection { position: get(&doc, c, "position").unwrap_or_default(), code: inner_text(&doc, c) })
                                .collect()
                        })
                        .unwrap_or_default();
                    s.lod_levels.push(LodLevel {
                        start_distance: get(&doc, sec, "startDistance").and_then(|v| v.trim().parse().ok()),
                        alpha_force_mode: get(&doc, sec, "alphaForceMode"),
                        attributes: attrs(&doc, sec),
                        code_injections,
                    });
                }
                _ => s.unknown.push(("CustomShader".into(), raw_xml(&doc, sec))),
            }
        }
        Ok(s)
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn description(&self) -> Option<&str> {
        self.attribute("description")
    }

    pub fn variation(&self, name: &str) -> Option<&ShaderVariation> {
        self.variations.iter().find(|v| v.name == name)
    }

    pub fn parameter(&self, name: &str) -> Option<&ShaderParameter> {
        self.parameters.iter().find(|p| p.name == name)
    }

    pub fn texture(&self, name: &str) -> Option<&ShaderTexture> {
        self.textures.iter().find(|t| t.name == name)
    }

    /// Aktive Gruppen: `base` + Gruppen der Variante (unbekannte/fehlende Variante → nur `base`).
    pub fn active_groups(&self, variation: Option<&str>) -> Vec<String> {
        let mut g = vec!["base".to_string()];
        if let Some(v) = variation.and_then(|v| self.variation(v)) {
            for x in &v.groups {
                if !g.contains(x) {
                    g.push(x.clone());
                }
            }
        }
        g
    }

    /// Präprozessor-Defines der aktiven Gruppen (z. B. `SEASONAL`, `ALPHA_MAP`).
    pub fn defines(&self, variation: Option<&str>) -> Vec<String> {
        let groups = self.active_groups(variation);
        self.groups.iter().filter(|g| groups.contains(&g.name) && !g.define.is_empty()).map(|g| g.define.clone()).collect()
    }
}

// ---------------------------------------------------------------------------------------------------------
// Präprozessor für Defines und aktive Codezeilen

/// Wertet die Präprozessor-Direktiven eines Code-Blocks für eine Define-Menge aus und liefert die Defines danach.
/// Unterstützt `#define/#undef/#if/#ifdef/#ifndef/#elif/#else/#endif` mit `defined(X)`, `!`, `&&`, `||` und
/// Klammern; Vergleiche und unbekannte Ausdrücke gelten als falsch (z. B. `GPU_PROFILE >= …`). Kommentare werden
/// entfernt.
pub fn preprocess_defines(code: &str, defines: &[String]) -> Vec<String> {
    preprocess(code, defines).0
}

/// Aktive Zeilen und Defines eines CodeInjection-Blocks.
pub fn preprocess(code: &str, defines: &[String]) -> (Vec<String>, String) {
    let code = strip_comments(code);
    let mut body = String::new();
    let mut out: Vec<String> = defines.to_vec();
    // Stapel: (aktiv, schon ein Zweig genommen, Eltern aktiv)
    let mut stack: Vec<(bool, bool, bool)> = Vec::new();
    let active = |stack: &[(bool, bool, bool)]| stack.last().is_none_or(|s| s.0);
    for line in code.lines() {
        let l = line.trim();
        let Some(d) = l.strip_prefix('#') else {
            if active(&stack) {
                body.push_str(line);
                body.push('\n');
            }
            continue;
        };
        let d = d.trim_start();
        let (kw, rest) = d.split_once(char::is_whitespace).map_or((d, ""), |(a, b)| (a, b.trim()));
        match kw {
            "if" | "ifdef" | "ifndef" => {
                let parent = active(&stack);
                let cond = match kw {
                    "ifdef" => out.iter().any(|x| x == rest),
                    "ifndef" => !out.iter().any(|x| x == rest),
                    _ => eval_condition(rest, &out),
                };
                stack.push((parent && cond, cond, parent));
            }
            "elif" => {
                if let Some(top) = stack.last_mut() {
                    let cond = !top.1 && eval_condition(rest, &out);
                    top.0 = top.2 && cond;
                    top.1 |= cond;
                }
            }
            "else" => {
                if let Some(top) = stack.last_mut() {
                    top.0 = top.2 && !top.1;
                    top.1 = true;
                }
            }
            "endif" => {
                stack.pop();
            }
            "define" if active(&stack) => {
                let name = rest.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
                if !name.is_empty() && !out.iter().any(|x| x == name) {
                    out.push(name.to_string());
                }
            }
            "undef" if active(&stack) => out.retain(|x| x != rest),
            _ if active(&stack) => {
                body.push_str(line);
                body.push('\n');
            }
            _ => {}
        }
    }
    (out, body)
}

pub fn strip_comments(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while !rest.is_empty() {
        let block = rest.find("/*");
        let line = rest.find("//");
        match (block, line) {
            (Some(b), l) if l.is_none_or(|l| b < l) => {
                out.push_str(&rest[..b]);
                rest = rest[b + 2..].find("*/").map_or("", |e| &rest[b + 2 + e + 2..]);
            }
            (_, Some(l)) => {
                out.push_str(&rest[..l]);
                rest = rest[l..].find('\n').map_or("", |e| &rest[l + e..]);
            }
            _ => {
                out.push_str(rest);
                rest = "";
            }
        }
    }
    out
}

/// `defined(A) && !defined(B) || (…)`; alles andere = falsch.
fn eval_condition(expr: &str, defines: &[String]) -> bool {
    let mut tokens = Vec::new();
    let b = expr.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_alphanumeric() || c == '_' {
            let s = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            tokens.push(expr[s..i].to_string());
        } else if (c == '&' || c == '|' || c == '=' || c == '>' || c == '<') && i + 1 < b.len() && matches!(b[i + 1], b'&' | b'|' | b'=') {
            tokens.push(expr[i..i + 2].to_string());
            i += 2;
        } else {
            tokens.push(c.to_string());
            i += 1;
        }
    }
    let mut p = CondParser { t: &tokens, i: 0, defines };
    let v = p.or();
    v && p.i == tokens.len()
}

struct CondParser<'a> {
    t: &'a [String],
    i: usize,
    defines: &'a [String],
}

impl CondParser<'_> {
    fn peek(&self) -> Option<&str> {
        self.t.get(self.i).map(String::as_str)
    }

    fn or(&mut self) -> bool {
        let mut v = self.and();
        while self.peek() == Some("||") {
            self.i += 1;
            v |= self.and();
        }
        v
    }

    fn and(&mut self) -> bool {
        let mut v = self.unary();
        while self.peek() == Some("&&") {
            self.i += 1;
            v &= self.unary();
        }
        v
    }

    fn unary(&mut self) -> bool {
        match self.peek() {
            Some("!") => {
                self.i += 1;
                !self.unary()
            }
            Some("(") => {
                self.i += 1;
                let v = self.or();
                if self.peek() == Some(")") {
                    self.i += 1;
                }
                v
            }
            Some("defined") => {
                self.i += 1;
                let paren = self.peek() == Some("(");
                if paren {
                    self.i += 1;
                }
                let name = self.peek().unwrap_or("").to_string();
                self.i += 1;
                if paren && self.peek() == Some(")") {
                    self.i += 1;
                }
                self.defines.contains(&name)
            }
            Some(_) => {
                // Zahl/Bezeichner/Vergleich: unbekannt → falsch; Rest des Vergleichs überspringen
                self.i += 1;
                while let Some(t) = self.peek() {
                    if matches!(t, "&&" | "||" | ")") {
                        break;
                    }
                    self.i += 1;
                }
                false
            }
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Shader-Familien

/// Darstellungsfamilie im Editor-Renderer, gewählt über den Dateinamen des Shaders.
/// Sichtbare Shader-Effekte haben bei Bedarf einen eigenen Zweig in `mesh.wgsl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShaderFamily {
    /// Kein Custom-Shader oder unbekannter Shader: Standard-PBR (Diffuse/Normal/Gloss).
    #[default]
    Standard,
    /// `treeBranchShader`: Laub/Äste (LOD0), Silhouette aus `mMaskMap` (Variante `SEASONAL`) bzw. `alphaMap`.
    TreeBranch,
    /// `billboardSemiOctahedronShader`: Baum-Impostor (LOD1), 8×8-Atlas über Halbkugel-Oktaeder.
    BillboardOctahedron,
    /// `fruitGrowthFoliageShader`: Foliage (Gras, Feldfrüchte, Büsche). Alpha aus `alphaMap` bzw. `mMaskMap`
    /// (`SEASONAL`), Ausschnitt immer; Variante `BILLBOARD*` = zur Kamera gedrehtes Quad mit 8-Ansichten-Atlas.
    FruitGrowthFoliage,
    /// `vertexPaintShader`: zweite Oberflächenschicht und Alpha-Verlauf aus Vertexfarben.
    VertexPaint,
    /// `puddleShader`: Varianten mit von Nässe abhängiger Deckkraft.
    Puddle,
    /// `snowHeapShader`: Schnee und Eiszapfen bleiben in der schneefreien Ansicht unsichtbar.
    SnowHeap,
    /// `oceanShader`: refraktive Wasserflächen, optional mit Fließrichtung aus einer Flow Map.
    Ocean,
    /// `placeableShader`/`buildingShader`/`vehicleShader`/… – Standard-PBR, nur `ALPHA_MAP` wird ausgewertet.
    Generic,
}

impl ShaderFamily {
    /// Familie zu einem Shader-Dateinamen (`$data/shaders/treeBranchShader.xml` → [`ShaderFamily::TreeBranch`]).
    pub fn from_filename(filename: &str) -> ShaderFamily {
        let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename).to_ascii_lowercase();
        let stem = base.strip_suffix(".xml").unwrap_or(&base);
        match stem {
            "treebranchshader" => ShaderFamily::TreeBranch,
            "billboardsemioctahedronshader" => ShaderFamily::BillboardOctahedron,
            "fruitgrowthfoliageshader" => ShaderFamily::FruitGrowthFoliage,
            "vertexpaintshader" => ShaderFamily::VertexPaint,
            "puddleshader" => ShaderFamily::Puddle,
            "snowheapshader" => ShaderFamily::SnowHeap,
            "oceanshader" => ShaderFamily::Ocean,
            _ => ShaderFamily::Generic,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ShaderFamily::Standard => t!("Default"),
            ShaderFamily::TreeBranch => t!("Tree leaves (treeBranch)"),
            ShaderFamily::BillboardOctahedron => t!("Tree impostor (hemi-octahedron)"),
            ShaderFamily::FruitGrowthFoliage => t!("Foliage (fruitGrowth)"),
            ShaderFamily::VertexPaint => t!("Vertex paint (terrain decals)"),
            ShaderFamily::Puddle => t!("Puddles (puddleShader)"),
            ShaderFamily::SnowHeap => t!("Snow and icicles (hidden)"),
            ShaderFamily::Ocean => t!("Water (oceanShader)"),
            ShaderFamily::Generic => t!("Default PBR (approximation)"),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Material-Auflösung

/// Material-Seite der Auflösung (aus `scene::Material`).
#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialShaderInput<'a> {
    /// `customShaderVariation`.
    pub variation: Option<&'a str>,
    /// `<CustomParameter name value>`.
    pub parameters: &'a [(String, String)],
    /// `<Custommap name fileId>`.
    pub custom_maps: &'a [(String, u32)],
    /// `alphaBlending="true"` (GIANTS-Define `ALPHA_BLENDED`).
    pub alpha_blending: bool,
}

/// Effektiver Parameter (Default aus der XML, Override aus dem Material).
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedParameter {
    pub name: String,
    pub kind: ParamType,
    pub group: String,
    pub default_value: Option<String>,
    /// Wert aus `<CustomParameter>`.
    pub override_value: Option<String>,
    /// Effektiver Wert (Override, sonst Default), auf 4 Komponenten aufgefüllt.
    pub value: [f32; 4],
    /// Array-Parameter (`arraySize`): Wert je Element aus `<CustomParameter name="name0">` usw., sonst
    /// `<Default index>`, sonst `defaultValue`.
    pub array_values: Vec<[f32; 4]>,
    pub description: Option<String>,
}

/// Effektive Custom-Map.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedMap {
    pub name: String,
    pub group: String,
    /// `fileId` aus `<Custommap>`.
    pub file_id: Option<u32>,
    /// `defaultFilename` der XML (gilt ohne `<Custommap>`).
    pub default_filename: Option<String>,
    pub srgb: bool,
}

/// Ergebnis von [`resolve`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedShader {
    pub variation: Option<String>,
    /// Variante existiert in der XML (bzw. keine angegeben).
    pub variation_known: bool,
    pub groups: Vec<String>,
    /// Defines der aktiven Gruppen (+ `ALPHA_BLENDED`).
    pub defines: Vec<String>,
    /// Defines nach dem Code der Variante und dem `CONFIG_DEFINES`-Block der ersten LodLevel (z. B. `ALPHA_TESTED`).
    pub config_defines: Vec<String>,
    /// Parameter der aktiven Gruppen, in XML-Reihenfolge.
    pub parameters: Vec<ResolvedParameter>,
    /// Custom-Maps der aktiven Gruppen, in XML-Reihenfolge.
    pub maps: Vec<ResolvedMap>,
    /// `<CustomParameter>` ohne passenden Parameter der aktiven Gruppen.
    pub unknown_parameters: Vec<String>,
    /// `<Custommap>` ohne passende Textur der aktiven Gruppen.
    pub unknown_maps: Vec<String>,
}

impl ResolvedShader {
    /// Define aktiv (Gruppen bzw. nach `CONFIG_DEFINES`).
    pub fn has_define(&self, d: &str) -> bool {
        self.defines.iter().chain(&self.config_defines).any(|x| x == d)
    }

    pub fn param(&self, name: &str) -> Option<&ResolvedParameter> {
        self.parameters.iter().find(|p| p.name == name)
    }

    /// Effektiver Wert eines Parameters (oder `fallback`, wenn er in den aktiven Gruppen fehlt).
    pub fn value(&self, name: &str, fallback: [f32; 4]) -> [f32; 4] {
        self.param(name).map_or(fallback, |p| p.value)
    }

    /// Wert eines Parameter-Slots: `name` oder Array-Element `name[i]` (fehlend = 0).
    pub fn slot_value(&self, slot: &str) -> [f32; 4] {
        match slot.strip_suffix(']').and_then(|s| s.split_once('[')) {
            Some((name, i)) => {
                let i: usize = i.parse().unwrap_or(usize::MAX);
                self.param(name).and_then(|p| p.array_values.get(i).copied()).unwrap_or([0.0; 4])
            }
            None => self.value(slot, [0.0; 4]),
        }
    }

    pub fn map(&self, name: &str) -> Option<&ResolvedMap> {
        self.maps.iter().find(|m| m.name == name)
    }
}

/// `<CustomParameter name="lightIds2">` gehört zum Array-Parameter `lightIds`.
fn is_array_element(name: &str, p: &ResolvedParameter) -> bool {
    !p.array_values.is_empty()
        && name.strip_prefix(p.name.as_str()).and_then(|i| i.parse::<usize>().ok()).is_some_and(|i| i < p.array_values.len())
}

/// Material gegen eine Shader-XML auflösen: aktive Gruppen aus der Variante, Parameterwerte (Default, überschrieben
/// durch `<CustomParameter>`), Custom-Maps (`<Custommap>` bzw. `defaultFilename`).
pub fn resolve(shader: &ShaderXml, m: &MaterialShaderInput) -> ResolvedShader {
    let groups = shader.active_groups(m.variation);
    let active = |g: &str| groups.iter().any(|x| x == g);
    let parameters: Vec<ResolvedParameter> = shader
        .parameters
        .iter()
        .filter(|p| active(&p.group))
        .map(|p| {
            let override_value = m.parameters.iter().find(|(n, _)| *n == p.name).map(|(_, v)| v.clone());
            let mut v = override_value.as_deref().map(parse_floats).unwrap_or_else(|| p.default_value.as_deref().map(parse_floats).unwrap_or_default());
            v.resize(4, 0.0);
            let four = |text: &str| {
                let mut f = parse_floats(text);
                f.resize(4, 0.0);
                [f[0], f[1], f[2], f[3]]
            };
            let array_values = (0..p.array_size.unwrap_or(0))
                .map(|i| {
                    let key = format!("{}{i}", p.name);
                    m.parameters
                        .iter()
                        .find(|(n, _)| *n == key)
                        .map(|(_, v)| four(v))
                        .or_else(|| p.array_defaults.iter().find(|(j, _)| *j == i).map(|(_, v)| four(v)))
                        .unwrap_or([v[0], v[1], v[2], v[3]])
                })
                .collect();
            ResolvedParameter {
                name: p.name.clone(),
                kind: p.kind.clone(),
                group: p.group.clone(),
                default_value: p.default_value.clone(),
                override_value,
                value: [v[0], v[1], v[2], v[3]],
                array_values,
                description: p.description.clone(),
            }
        })
        .collect();
    let maps: Vec<ResolvedMap> = shader
        .textures
        .iter()
        .filter(|t| active(&t.group))
        .map(|t| ResolvedMap {
            name: t.name.clone(),
            group: t.group.clone(),
            file_id: m.custom_maps.iter().find(|(n, _)| *n == t.name).map(|(_, f)| *f),
            default_filename: t.default_filename.clone(),
            srgb: t.is_srgb(),
        })
        .collect();
    let mut defines = shader.defines(m.variation);
    if m.alpha_blending {
        defines.push("ALPHA_BLENDED".into());
    }
    // Code der Variante (Defines), danach CONFIG_DEFINES
    let mut config_defines = match m.variation.and_then(|v| shader.variation(v)).and_then(|v| v.code.as_deref()) {
        Some(code) => preprocess_defines(code, &defines),
        None => defines.clone(),
    };
    if let Some(code) = shader.lod_levels.first().and_then(|l| l.injection("CONFIG_DEFINES")) {
        config_defines = preprocess_defines(code, &config_defines);
    }
    ResolvedShader {
        variation: m.variation.map(str::to_string),
        variation_known: m.variation.is_none_or(|v| shader.variation(v).is_some()),
        defines,
        config_defines,
        unknown_parameters: m
            .parameters
            .iter()
            .filter(|(n, _)| !parameters.iter().any(|p| p.name == *n || is_array_element(n, p)))
            .map(|(n, _)| n.clone())
            .collect(),
        unknown_maps: m.custom_maps.iter().filter(|(n, _)| !maps.iter().any(|x| x.name == *n)).map(|(n, _)| n.clone()).collect(),
        groups,
        parameters,
        maps,
    }
}

// ---------------------------------------------------------------------------------------------------------
// Halbkugel-Oktaeder-Impostor (billboardSemiOctahedronShader)

/// Atlas-Koordinate `[0,1]²` zu einer Blickrichtung (Objektraum, Pivot → Kamera, obere Halbkugel).
/// Entspricht `normalVectorToHemiOctahedronUV` der Shader-XML.
pub fn hemi_octahedron_uv(dir: [f32; 3]) -> [f32; 2] {
    let s = dir[0].abs() + dir[1].abs() + dir[2].abs();
    let (mut x, y, mut z) = (dir[0] / s, dir[1] / s, dir[2] / s);
    if y < 0.0 {
        let (ax, az) = (x.abs(), z.abs());
        x = dir[0].signum() * (1.0 - az);
        z = dir[2].signum() * (1.0 - ax);
    }
    [(x + z) * 0.5 + 0.5, (z - x) * 0.5 + 0.5]
}

/// Blickrichtung (normiert) zu einer Atlas-Koordinate `[0,1]²` (`hemiOctahedronUVToNormalVector`).
pub fn hemi_octahedron_dir(uv: [f32; 2]) -> [f32; 3] {
    let x = uv[0] - uv[1];
    let z = -1.0 + uv[0] + uv[1];
    let y = 1.0 - x.abs() - z.abs();
    let l = (x * x + y * y + z * z).sqrt();
    [x / l, y / l, z / l]
}

/// Kachel (Spalte, Zeile im GIANTS-Raster, Zeile 0 = **unterste** Bildzeile) zur Blickrichtung, Raster `grid`×`grid`
/// (`atlasGridSize`, Standard 8): `floor(uv · (grid − 1))`, die nächste Kachel ist der Eckpunkt des Rasters.
/// Die Kachelmitte von (i, j) zeigt in Richtung `hemi_octahedron_dir((i, j) / (grid − 1))`.
pub fn impostor_frame(dir: [f32; 3], grid: u32) -> [u32; 2] {
    let n1 = grid.saturating_sub(1) as f32;
    let uv = hemi_octahedron_uv([dir[0], dir[1].max(0.0), dir[2]]);
    let g = [(uv[0] * n1).clamp(0.0, n1), (uv[1] * n1).clamp(0.0, n1)];
    [(g[0] + 0.5).floor().min(n1) as u32, (g[1] + 0.5).floor().min(n1) as u32]
}

/// Bildzeile (von oben, wie im Speicher der Textur) zur GIANTS-Rasterzeile: Der Shader arbeitet mit
/// `FLIP_TEXCOORD_Y` (V nach oben), Rasterzeile 0 liegt unten im Bild [V an Atlas-Silhouetten, siehe Doku].
pub fn impostor_image_row(frame_row: u32, grid: u32) -> u32 {
    grid - 1 - frame_row.min(grid - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<CustomShader version=\"5\" description=\"Test\">
    <Groups>
        <Group name=\"seasonal\" define=\"SEASONAL\"/>
        <Group name=\"alphaMap\" define=\"ALPHA_MAP\" />
    </Groups>
    <Parameters>
        <Parameter name=\"a\" target=\"a\" type=\"float4\" group=\"base\" defaultValue=\"1.0 2.0 3.0 0\" minValue=\"0 0 0 0\" maxValue=\"1 1 1 1\" description=\"x\\ny\"/>
        <Parameter name=\"tint\" target=\"tint\" type=\"float3\" group=\"seasonal\" defaultValue=\"0.30 0.30 0.40\"/>
        <Parameter name=\"grid\" target=\"grid\" type=\"float2\" group=\"base\" defaultValue=\"8 8 0 0\"/>
        <Parameter name=\"arr\" target=\"arr\" type=\"float4\" group=\"base\" arraySize=\"2\">
            <Default index=\"0\">1 0 0 1</Default>
            <Default index=\"1\">0 1 0 1</Default>
        </Parameter>
    </Parameters>
    <Textures>
        <Texture name=\"mMaskMap\" group=\"seasonal\" defaultColorProfile=\"linearRGB\"/>
        <Texture name=\"alphaMap\" group=\"alphaMap\" defaultColorProfile=\"linearRGB\" defaultFilename=\"$data/shared/default_alpha.png\"/>
        <Texture name=\"color\" defaultColorProfile=\"sRGB\"/>
    </Textures>
    <Variations>
        <Variation name=\"SEASONAL\" groups=\"base seasonal\" description=\"s\">
            <UvUsages><UvUsage textureName=\"baseMap\" uvType=\"uv0\" uvScale=\"0.5\"/></UvUsages>
        </Variation>
        <Variation name=\"ALPHA_MAP\" groups=\"base alphaMap\"/>
        <Variation name=\"coded\" groups=\"base\">
<![CDATA[
    #define CODED
]]>
        </Variation>
    </Variations>
    <Fancy thing=\"1\"><Sub/></Fancy>
    <LodLevel startDistance=\"0\" alphaForceMode=\"use\">
        <CodeInjections>
            <CodeInjection position=\"ALPHA_FS\">
<![CDATA[
#if defined(ALPHA_MAP)
    alpha = tex2DSample(alphaMap, s, uv).x;
#endif
]]>
            </CodeInjection>
        </CodeInjections>
    </LodLevel>
</CustomShader>";

    #[test]
    fn parses_all_sections() {
        let s = ShaderXml::from_bytes(XML.as_bytes()).unwrap();
        assert_eq!(s.attribute("version"), Some("5"));
        assert_eq!(s.groups.len(), 2);
        assert_eq!(s.parameters.len(), 4);
        let a = s.parameter("a").unwrap();
        assert_eq!(a.kind, ParamType::Float(4));
        assert_eq!(a.default_floats(), vec![1.0, 2.0, 3.0, 0.0]);
        assert_eq!(a.description.as_deref(), Some("x\\ny"), "GIANTS schreibt \\n literal");
        assert_eq!(s.parameter("grid").unwrap().default_floats(), vec![8.0, 8.0], "auf Typ gekürzt");
        let arr = s.parameter("arr").unwrap();
        assert_eq!((arr.array_size, arr.array_defaults.len()), (Some(2), 2));
        assert_eq!(arr.array_defaults[1], (1, "0 1 0 1".to_string()));
        assert_eq!(s.textures.len(), 3);
        assert_eq!(s.texture("color").unwrap().group, "base", "fehlende Gruppe = base");
        assert!(s.texture("color").unwrap().is_srgb() && !s.texture("mMaskMap").unwrap().is_srgb());
        assert_eq!(s.variations.len(), 3);
        assert_eq!(s.variation("coded").unwrap().code.as_deref(), Some("    #define CODED"));
        assert_eq!(s.variation("SEASONAL").unwrap().code, None);
        assert_eq!(s.variation("SEASONAL").unwrap().uv_usages[0].uv_scale.as_deref(), Some("0.5"));
        assert_eq!(s.lod_levels.len(), 1);
        let code = s.lod_levels[0].injection("ALPHA_FS").unwrap();
        assert!(code.starts_with("#if defined(ALPHA_MAP)") && code.ends_with("#endif"), "{code:?}");
        assert_eq!(s.unknown.len(), 1);
        assert!(s.unknown[0].1.starts_with("<Fancy thing=\"1\">"), "{:?}", s.unknown);
        assert_eq!(s.defines(Some("SEASONAL")), vec!["SEASONAL"]);
        assert_eq!(s.defines(None), Vec::<String>::new());
        assert_eq!(s.defines(Some("gibtsnicht")), Vec::<String>::new());
    }

    #[test]
    fn rejects_non_shader() {
        assert!(matches!(ShaderXml::parse("<i3D/>"), Err(ShaderXmlError::NotAShader(t)) if t == "i3D"));
        assert!(ShaderXml::parse("<CustomShader>").is_err());
    }

    #[test]
    fn material_resolution_defaults_overrides_and_maps() {
        let s = ShaderXml::parse(XML).unwrap();
        let params = vec![("tint".to_string(), "0.1 0.1 0.2".to_string()), ("bogus".to_string(), "1".to_string())];
        let maps = vec![("mMaskMap".to_string(), 5), ("alphaMap".to_string(), 6)];
        let r = resolve(&s, &MaterialShaderInput { variation: Some("SEASONAL"), parameters: &params, custom_maps: &maps, alpha_blending: false });
        assert!(r.variation_known && r.has_define("SEASONAL") && !r.has_define("ALPHA_MAP"));
        assert_eq!(r.groups, vec!["base", "seasonal"]);
        let names: Vec<&str> = r.parameters.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["a", "tint", "grid", "arr"]);
        assert_eq!(r.value("tint", [0.0; 4]), [0.1, 0.1, 0.2, 0.0]);
        assert_eq!(r.param("tint").unwrap().override_value.as_deref(), Some("0.1 0.1 0.2"));
        assert_eq!(r.value("a", [0.0; 4]), [1.0, 2.0, 3.0, 0.0]);
        assert_eq!(r.value("fehlt", [9.0; 4]), [9.0; 4]);
        assert_eq!(r.map("mMaskMap").unwrap().file_id, Some(5));
        assert!(r.map("alphaMap").is_none(), "Gruppe alphaMap nicht aktiv");
        assert_eq!(r.unknown_parameters, vec!["bogus"]);
        assert_eq!(r.unknown_maps, vec!["alphaMap"]);
        // ALPHA_MAP ohne Custommap → defaultFilename
        let r = resolve(&s, &MaterialShaderInput { variation: Some("ALPHA_MAP"), ..Default::default() });
        let am = r.map("alphaMap").unwrap();
        assert_eq!((am.file_id, am.default_filename.as_deref()), (None, Some("$data/shared/default_alpha.png")));
        let r = resolve(&s, &MaterialShaderInput { variation: Some("coded"), ..Default::default() });
        assert!(r.has_define("CODED") && !r.defines.contains(&"CODED".to_string()));
        let r = resolve(&s, &MaterialShaderInput { variation: Some("XYZ"), ..Default::default() });
        assert!(!r.variation_known);
        assert_eq!(r.groups, vec!["base"]);
    }

    #[test]
    fn preprocessor_defines() {
        let d = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let code = "/*\n#define COMMENTED\n*/\n#if defined(ALPHA_MAP) && !defined(ALPHA_BLENDED)\n    #define ALPHA_TESTED // x\n#endif\n\
                    #if GPU_PROFILE >= GPU_PROFILE_HIGH\n#define POM\n#else\n#define NO_POM\n#endif\n#ifdef TREE\n#undef TREE\n#elif defined(X)\n#define Y\n#endif";
        assert_eq!(preprocess_defines(code, &d(&["ALPHA_MAP"])), d(&["ALPHA_MAP", "ALPHA_TESTED", "NO_POM"]));
        assert_eq!(preprocess_defines(code, &d(&["ALPHA_MAP", "ALPHA_BLENDED"])), d(&["ALPHA_MAP", "ALPHA_BLENDED", "NO_POM"]));
        assert_eq!(preprocess_defines(code, &d(&["TREE", "X"])), d(&["X", "NO_POM"]));
        assert_eq!(preprocess_defines(code, &d(&["X"])), d(&["X", "NO_POM", "Y"]));
        assert!(eval_condition("(defined(A) || defined(B)) && !defined(C)", &d(&["B"])));
        assert!(!eval_condition("defined(A) || 1", &d(&[])));
    }

    #[test]
    fn family_from_filename() {
        assert_eq!(ShaderFamily::from_filename("$data/shaders/treeBranchShader.xml"), ShaderFamily::TreeBranch);
        assert_eq!(ShaderFamily::from_filename("C:\\x\\billboardSemiOctahedronShader.xml"), ShaderFamily::BillboardOctahedron);
        assert_eq!(ShaderFamily::from_filename("$data/shaders/placeableShader.xml"), ShaderFamily::Generic);
        assert_eq!(ShaderFamily::from_filename("$data/shaders/fruitGrowthFoliageShader.xml"), ShaderFamily::FruitGrowthFoliage);
        assert_eq!(ShaderFamily::from_filename("$data/shaders/billboardShader.xml"), ShaderFamily::Generic);
    }

    fn norm(v: [f32; 3]) -> [f32; 3] {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    }

    #[test]
    fn hemi_octahedron_known_directions() {
        // Rasterecken = horizontale Blickrichtungen, Mitte = von oben
        let cases: [([f32; 3], [u32; 2]); 5] =
            [([0.0, 0.0, -1.0], [0, 0]), ([0.0, 0.0, 1.0], [7, 7]), ([1.0, 0.0, 0.0], [7, 0]), ([-1.0, 0.0, 0.0], [0, 7]), ([0.0, 1.0, 0.0], [4, 4])];
        for (d, f) in cases {
            assert_eq!(impostor_frame(d, 8), f, "{d:?}");
        }
        // unter dem Horizont wird auf die Halbkugel geklemmt
        assert_eq!(impostor_frame(norm([0.0, -0.5, -1.0]), 8), [0, 0]);
        assert_eq!(impostor_image_row(0, 8), 7);
        assert_eq!(impostor_image_row(7, 8), 0);
    }

    #[test]
    fn hemi_octahedron_roundtrip() {
        // Richtung → uv → Richtung (obere Halbkugel) und Kachelmitte → Richtung → gleiche Kachel
        for i in 0..=20 {
            for j in 0..=20 {
                let uv = [i as f32 / 20.0, j as f32 / 20.0];
                let d = hemi_octahedron_dir(uv);
                assert!(d[1] >= -1e-6, "obere Halbkugel {uv:?}");
                let back = hemi_octahedron_uv(d);
                assert!((back[0] - uv[0]).abs() < 1e-4 && (back[1] - uv[1]).abs() < 1e-4, "{uv:?} → {d:?} → {back:?}");
            }
        }
        for fx in 0..8u32 {
            for fy in 0..8u32 {
                let d = hemi_octahedron_dir([fx as f32 / 7.0, fy as f32 / 7.0]);
                assert_eq!(impostor_frame(d, 8), [fx, fy]);
            }
        }
    }
}
