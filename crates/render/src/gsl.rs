//! GSL-Übersetzer für die Placeable-Vorschau. Nur bekannte Operationen
//! erzeugen WGSL. Materialwerte und Textur-IDs bleiben Daten im Materialpuffer.
use assets::shader_xml::{self, ResolvedShader, ShaderXml};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Program {
    /// Nur bei verifizierter Basegame-XML einschließlich aller Includes.
    #[serde(skip)]
    pub disk_key: Option<crate::shader_disk::Key>,
    stages: std::collections::BTreeMap<String, String>,
    pub(crate) terrain: bool,
    /// Liest die Szene hinter der Fläche (Brechung).
    pub(crate) scene: bool,
    pub(crate) cutout: bool,
    helpers: String,
    /// Parameter je vec4-Slot (`name` bzw. `name[i]` für Array-Parameter).
    pub parameters: Vec<String>,
    pub maps: Vec<String>,
    /// Alpha-Test deckender Materialien.
    pub alpha_test: crate::gslc::AlphaTest,
    /// Ausgelassene oder vereinfachte Teile des Shaders (lesbar, für das Material-Fenster).
    pub omitted: Vec<String>,
    /// Allgemeine Übersetzung (render::gslc).
    pub(crate) generic: Option<crate::gslc::Generic>,
}

impl Program {
    /// Nur die erzeugten Programmteile prüfen. Der gemeinsame Host definiert
    /// gsl_time auch für statische Materialien.
    pub(crate) fn uses_time(&self) -> bool {
        self.generic.as_ref().is_some_and(|g| g.items.iter().any(|(_, code)| code.contains("gsl_time()")))
    }

    pub(crate) fn generic(
        g: crate::gslc::Generic,
        parameters: Vec<String>,
        maps: Vec<String>,
        cutout: bool,
        alpha_test: crate::gslc::AlphaTest,
        omitted: Vec<String>,
        [terrain, scene]: [bool; 2],
    ) -> Program {
        Program {
            disk_key: None,
            stages: Default::default(),
            terrain,
            scene,
            cutout,
            helpers: String::new(),
            parameters,
            maps,
            alpha_test,
            omitted,
            generic: Some(g),
        }
    }

    /// Programm der allgemeinen Übersetzung (statt der Placeable-Übersetzung).
    pub fn is_generic(&self) -> bool {
        self.generic.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding<T> {
    pub program: Arc<Program>,
    pub params: [[f32; 4]; crate::gslc::MAX_PARAMS],
    pub textures: Vec<(T, bool)>,
}

fn tokens(mut s: &str) -> Vec<&str> {
    let mut out = vec![];
    while !s.is_empty() {
        s = s.trim_start();
        let Some(c) = s.chars().next() else { break };
        let n = if c.is_ascii_alphanumeric() || c == '_' {
            s.find(|x: char| {
                !(x.is_ascii_alphanumeric() || x == '_' || (c.is_ascii_digit() && x == '.'))
            })
            .unwrap_or(s.len())
        } else if ["*=", "+=", "-=", "/=", ">=", "<=", "==", "!=", "&&", "||"]
            .iter()
            .any(|op| s.starts_with(op))
        {
            2
        } else {
            c.len_utf8()
        };
        out.push(&s[..n]);
        s = &s[n..];
    }
    out
}

fn ty(t: &str) -> Option<&'static str> {
    match t {
        "float" => Some("f32"),
        "float2" => Some("vec2f"),
        "float3" => Some("vec3f"),
        "float4" => Some("vec4f"),
        "float3x3" => Some("mat3x3f"),
        _ => None,
    }
}

fn slot(names: &mut Vec<String>, name: &str, limit: usize) -> Result<usize, String> {
    if let Some(i) = names.iter().position(|s| s == name) {
        return Ok(i);
    }
    if names.len() >= limit {
        return Err(t!("No free material slot for {name}"));
    }
    names.push(name.into());
    Ok(names.len() - 1)
}

fn block_end(t: &[&str]) -> Result<usize, String> {
    let mut level = 0;
    for (i, s) in t.iter().enumerate() {
        match *s {
            "{" => level += 1,
            "}" => {
                level -= 1;
                if level == 0 {
                    return Ok(i);
                }
            }
            _ => {}
        }
    }
    Err(t!("Block not closed").into())
}

struct Compiler<'a> {
    xml: &'a ShaderXml,
    resolved: &'a ResolvedShader,
    program: Program,
    library: String,
    defines: Vec<String>,
    expanding: Vec<String>,
}

impl Compiler<'_> {
    // Hilfsfunktionen aus den Includes nur übersetzen, wenn der aktive Zweig sie verwendet.
    fn helper(&mut self, name: &str) -> Result<(), String> {
        if self.program.helpers.contains(&format!("fn gsl_ID_{name}(")) {
            return Ok(());
        }
        if self.expanding.len() >= 8 || self.expanding.iter().any(|n| n == name) {
            return Err(t!("Recursive function {name}"));
        }
        self.expanding.push(name.into());
        let lib = self.library.clone();
        let all = tokens(&lib);
        for (i, w) in all.windows(3).enumerate() {
            let Some(ret) = ty(w[0]) else { continue };
            if w[1] != name || w[2] != "(" {
                continue;
            }
            let mut t = &all[i + 3..];
            if t.first() == Some(&")") {
                t = &t[1..];
            }
            let mut args = vec![];
            let mut locals = vec![];
            let mut init = String::new();
            while let [kind, arg, sep, rest @ ..] = t {
                let Some(kind) = ty(kind) else { break };
                args.push(format!("a_{arg}: {kind}"));
                locals.push((arg.to_string(), kind));
                init += &format!("var v_{arg} = a_{arg};\n");
                t = rest;
                if *sep != "," {
                    break;
                }
            }
            if t.first() != Some(&"{") {
                continue;
            }
            let end = block_end(t)?;
            let body = self.translate(&t[1..end], locals, true)?;
            self.program.helpers += &format!(
                "fn gsl_ID_{name}({}) -> {ret} {{\n{init}{body}\n}}\n",
                args.join(", ")
            );
            self.expanding.pop();
            return Ok(());
        }
        Err(t!("Missing GSL function {name}"))
    }

    fn translate(
        &mut self,
        mut t: &[&str],
        mut locals: Vec<(String, &'static str)>,
        helper: bool,
    ) -> Result<String, String> {
        let mut out = String::new();
        if t.len() > 2048 {
            return Err(t!("GSL block too large").into());
        }
        while !t.is_empty() {
            let s = t[0];
            let mut n = 1;
            let word = match t {
                // Wetterzustand der Editor-Vorschau.
                ["if", "(", "globals", ".", "gIsSnowing", ")", "{", ..] => {
                    n = 6;
                    "if snowActive".into()
                }
                ["object" | "instance", ".", target, ..] if !helper => {
                    n = 3;
                    let value = self.param(target)?;
                    if value.ends_with(".x") && matches!(t.get(3..5), Some([".", "r" | "x"])) {
                        n += 2;
                    }
                    value
                }
                [var, ".", "xy", "+=", ..]
                    if locals.iter().any(|(v, k)| v == var && *k == "vec3f") =>
                {
                    // WGSL erlaubt keine Zuweisung an mehrere Komponenten gleichzeitig.
                    let end = t
                        .iter()
                        .position(|&x| x == ";")
                        .ok_or(t!("Assignment without end"))?;
                    let expr = self.translate(&t[4..end], locals.clone(), helper)?;
                    n = end;
                    format!("v_{var} = vec3f(v_{var}.xy + {expr},v_{var}.z)")
                }
                ["const", ..] => {
                    t = &t[1..];
                    continue;
                }
                ["float", a, ",", b, ";", ..] => {
                    locals.extend([(a.to_string(), "f32"), (b.to_string(), "f32")]);
                    n = 5;
                    format!("var v_{a}: f32; var v_{b}: f32;")
                }
                ["sincos", "(", angle, ",", a, ",", b, ")", ..] => {
                    n = 8;
                    format!("v_{a} = sin(v_{angle}); v_{b} = cos(v_{angle})")
                }
                ["In", ".", "position", ..] => {
                    n = 3;
                    "in.position".into()
                }
                ["In", ".", "color", ..] => {
                    n = 3;
                    "in.paint".into()
                }
                ["In", ".", "gMask", ..] => {
                    n = 3;
                    "shakeMask".into()
                }
                ["In", ".", "gHarvestSqueezeMask", ..] => {
                    n = 3;
                    "squeezeMask".into()
                }
                ["In", ".", "vs", ".", "defaultTexCoords", ..] => {
                    n = 5;
                    "uv".into()
                }
                [
                    "convertDefaultTexCoords",
                    "(",
                    "In",
                    ",",
                    "object",
                    ",",
                    "In",
                    ".",
                    "texCoords1",
                    ".",
                    "xy",
                    ")",
                    ..,
                ] => {
                    n = 12;
                    "in.uv1".into()
                }
                ["getWindDirection", "(", ")", ..] => {
                    n = 3;
                    "vec3f(1.0,0.0,0.0)".into()
                }
                ["getWindStrength", "(", ")", ..] => {
                    n = 3;
                    "cam.weather.x".into()
                }
                ["cShared0", ..] => "cam.weather.x".into(),
                ["frac", ..] => "fract".into(),
                ["globals", ".", "gSnowMaskGradient", ..] => {
                    n = 3;
                    "snowGradient".into()
                }
                ["globals", ".", field, ..] if !helper => {
                    n = 3;
                    match *field {
                        "gTerrainHeightMask" => "terrainHeight".into(),
                        "gTerrainDiffuse" => "groundSample.color".into(),
                        "gTerrainNormal" => "groundSample.normal".into(),
                        "gTerrainRoughness" => "groundSample.roughness".into(),
                        "gSnowSpecular" | "gMossMask" | "gMossMapDetail" | "gNormalMapDetail"
                        | "gSnowDiffuse" | "gSnowMask" => field.to_string(),
                        _ => return Err(t!("Unknown field {field}")),
                    }
                }
                ["instanceState", ..] => "in.sections".into(),
                ["normal", ..] if !helper => "n".into(),
                ["roughness" | "bakedAO" | "metalness", ..] if !helper => s.into(),
                [
                    "getHeightAboveTerrain",
                    "(",
                    "worldPos",
                    ",",
                    displacement,
                    ")",
                    ..,
                ] => {
                    n = 6;
                    format!(
                        "(worldPos.y - groundSample.height - v_{displacement} * groundSample.displacement)"
                    )
                }
                ["floor" | "cross" | "distance" | "smoothstep" | "round", ..] => s.into(),
                [
                    "tex2DSample",
                    "(",
                    name,
                    ",",
                    "standardMaterialSampler",
                    ",",
                    "ALBEDO_MAP_TEXCOORDS",
                    ")",
                    ..,
                ] if !helper => {
                    self.resolved
                        .map(name)
                        .ok_or_else(|| t!("Texture {name}"))?;
                    let map = self.map(name)?;
                    n = 8;
                    format!(
                        "select(vec4f(diffuseColor,1.0), sample_tex({map}, uv, ddx, ddy), tex_on && {map} != 0u)"
                    )
                }
                ["diffuseColor", ".", "rgb" | "xyz", ..] if !helper => {
                    n = 3;
                    "diffuseColor".into()
                }
                ["diffuseColor" | "facing", ..] if !helper => s.into(),
                [".", sw, ..] if sw.len() <= 4 && sw.chars().all(|c| "rgbaxyzw".contains(c)) => {
                    n = 2;
                    format!(".{sw}")
                }
                [kind, "(", ..] if ty(kind).is_some() => {
                    if *kind == "float3x3" {
                        "gsl_matrix".into()
                    } else {
                        ty(kind).unwrap().into()
                    }
                }
                ["float3", "mOffset", "=", "sin", ..] => {
                    n = 2;
                    locals.push(("mOffset".into(), "f32"));
                    "var v_mOffset: f32".into()
                }
                ["float3", var, "=", _, "*", "mOffset", ..] => {
                    n = 2;
                    locals.push((var.to_string(), "f32"));
                    format!("var v_{var}: f32")
                }
                [kind, var, ..] if ty(kind).is_some() => {
                    locals.push((var.to_string(), ty(kind).unwrap()));
                    n = 2;
                    format!("var v_{var}: {}", ty(kind).unwrap())
                }
                ["lerp", ..] => "mix".into(),
                ["mul", ..] => "gsl_mul".into(),
                ["getFresnel", ..] => "gsl_fresnel".into(),
                [
                    "cos" | "sin" | "dot" | "saturate" | "abs" | "min" | "max" | "clamp" | "pow"
                    | "sqrt" | "if" | "else",
                    ..,
                ] => s.into(),
                ["return", ..] if helper => s.into(),
                [
                    "(" | ")" | "{" | "}" | ";" | "," | "+" | "-" | "*" | "/" | "=" | "*=" | "+="
                    | "-=" | "/=" | ">" | "<" | ">=" | "<=" | "==" | "!=" | "&&" | "||" | "!",
                    ..,
                ] => s.into(),
                _ if s.parse::<f32>().is_ok() => s.into(),
                [var, ".", "x" | "r", ..]
                    if locals.iter().any(|(v, k)| v == var && *k == "f32") =>
                {
                    n = 3;
                    format!("v_{var}")
                }
                [var, ".", sw @ ("xx" | "xxx" | "xxxx"), ..]
                    if locals.iter().any(|(v, kind)| v == var && *kind == "f32") =>
                {
                    n = 3;
                    format!("vec{}f(v_{var})", sw.len())
                }
                _ if locals.iter().any(|(v, _)| v == s) => format!("v_{s}"),
                ["cShared4", ..] => "cam.weather.y".into(),
                [name, "(", ..] => {
                    self.helper(name)?;
                    format!("gsl_ID_{name}")
                }
                _ => return Err(t!("Not supported: {s}")),
            };
            out.push_str(&word);
            out.push(if word.ends_with(';') { '\n' } else { ' ' });
            t = &t[n..];
        }
        Ok(out)
    }
}

const BUILTINS: &str = r#"
// GSL-Matrixkonstruktoren nehmen Zeilen entgegen, WGSL Spalten.
fn gsl_matrix(a:f32,b:f32,c:f32,d:f32,e:f32,f:f32,g:f32,h:f32,i:f32)->mat3x3f {
    return transpose(mat3x3f(a,b,c,d,e,f,g,h,i));
}
fn gsl_mul(m:mat3x3f,v:vec3f)->vec3f { return m*v; }
// Engine-Intrinsic, Schlick-Näherung
fn gsl_fresnel(f:f32, bias:f32, power:f32)->f32 {
    return bias + (1.0-bias)*pow(1.0-saturate(f),power);
}
"#;

/// Parameter mit `perShapeInstance="true"` und ihr Platz in [`Overrides`]. Namen, die nie im selben Shader vorkommen,
/// teilen sich einen Platz.
const INSTANCE_SLOTS: [(&str, usize); 12] = [
    ("yOffset", 0),
    ("hideSectionStates", 1),
    ("shakeScale", 2),
    ("harvestPosition", 3),
    ("harvestSqueezePosition", 4),
    ("harvestSqueezeScale", 5),
    ("intensitySize", 1),
    ("emitColor", 2),
    ("borderColor", 3),
    ("dashNumLength", 4),
    ("scrollPos", 1),
    ("prevScrollPos", 2),
];

pub(crate) fn instance_slot(name: &str) -> Option<usize> {
    INSTANCE_SLOTS.iter().find(|s| s.0 == name).map(|s| s.1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Overrides {
    pub(crate) mask: u32,
    pub(crate) values: [[f32; 4]; 6],
}

/// Bit in [`Overrides::mask`]: Wetter-/Tagesbedingung der Node nicht erfüllt (`instance.visibility` = 0).
pub(crate) const CONDITION_FAILED: u32 = 1 << 31;

impl Overrides {
    /// `instance.visibility` der Engine auf 0 setzen: Nachtbeleuchtung bleibt am Tag aus (`glowShader`).
    pub fn fail_condition(&mut self) {
        self.mask |= CONDITION_FAILED;
    }

    pub fn set_condition_failed(&mut self, failed: bool) {
        self.mask = self.mask & !CONDITION_FAILED | if failed { CONDITION_FAILED } else { 0 };
    }

    pub fn condition_failed(&self) -> bool {
        self.mask & CONDITION_FAILED != 0
    }

    pub fn set(&mut self, name: &str, values: &[f32]) {
        if let Some(i) = instance_slot(name) {
            self.mask |= 1 << i;
            for (dst, src) in self.values[i].iter_mut().zip(values) {
                *dst = *src
            }
        }
    }
}

impl Compiler<'_> {
    fn active(&self, name: &str) -> bool {
        self.defines.iter().any(|d| d == name)
    }

    fn block(&self, name: &str) -> String {
        let text = self.xml.lod_levels[0]
            .injection(name)
            .unwrap_or_default()
            .replace("GPU_PROFILE >= GPU_PROFILE_HIGH", "defined(BETTER_GE_HIGH)");
        shader_xml::preprocess(&text, &self.defines).1
    }

    fn emit(&mut self, stage: &'static str, code: String) {
        if !code.trim().is_empty() {
            self.program
                .stages
                .entry(stage.to_owned())
                .or_default()
                .push_str(&code)
        }
    }

    fn param(&mut self, target: &str) -> Result<String, String> {
        let p = self
            .xml
            .parameters
            .iter()
            .find(|p| p.target == target || (p.target.is_empty() && p.name == target))
            .filter(|p| self.resolved.param(&p.name).is_some())
            .ok_or_else(|| format!("Parameter {target}"))?;
        let i = slot(&mut self.program.parameters, &p.name, 16)?;
        let suffix = match p.kind.components() {
            1 => ".x",
            2 => ".xy",
            3 => ".xyz",
            4 => "",
            _ => return Err(target.into()),
        };
        let mut expr = format!("mat.gsl_params[{i}]");
        if p.per_shape_instance {
            let j = instance_slot(target).ok_or_else(|| t!("Instance parameter {target}"))?;
            expr = format!(
                "select({expr},inst.overrides[{j}], (inst.params.w & {}u)!=0u)",
                1 << j
            );
        }
        Ok(expr + suffix)
    }

    fn map(&mut self, name: &str) -> Result<String, String> {
        self.resolved
            .map(name)
            .ok_or_else(|| t!("Texture {name}"))?;
        let i = slot(&mut self.program.maps, name, 8)?;
        Ok(format!("mat.gsl_maps[{}][{}]", i / 4, i % 4))
    }

    fn vertex(&mut self) -> Result<(), String> {
        let entry = self.block("GET_POSITION_VS");
        if entry.is_empty() {
            return Ok(());
        }
        let vs = self.block("LIB_FUNCTION_VS");
        let entry_tokens = tokens(&entry);
        let name = entry_tokens
            .windows(4)
            .find(|w| w[0] == "mDeformed" && w[1] == "=" && w[3] == "(")
            .map(|w| w[2])
            .ok_or(t!("GET_POSITION_VS: unknown call"))?;
        let all = tokens(&vs);
        let start = all
            .windows(3)
            .position(|w| w == ["float3", name, "("])
            .ok_or_else(|| t!("Function {name} missing"))?;
        let start = start
            + all[start..]
                .iter()
                .position(|&t| t == "{")
                .ok_or(t!("VS function without block"))?;
        let end = start + block_end(&all[start..])?;
        let body = &all[start + 1..end];
        let mut init = String::from("var v_mTime = cam.sun_color.w;\n");
        let mut locals = vec![("mTime".to_string(), "f32")];
        for (arg, parameter, kind) in [
            ("windFrequency", "windFrequency", "f32"),
            ("intensity", "animationIntensity", "f32"),
            ("floatSettings", "simpleFloating", "vec3f"),
        ] {
            if body.contains(&arg) {
                init += &format!("var v_{arg} = {};\n", self.param(parameter)?);
                locals.push((arg.to_string(), kind));
            }
        }
        for (arg, value, kind) in [
            ("windStrength", "cam.weather.x", "f32"),
            ("inPos", "in.position", "vec3f"),
        ] {
            if body.contains(&arg) {
                init += &format!("let v_{arg} = {value};\n");
                locals.push((arg.to_string(), kind));
            }
        }
        if self.active("HARVEST_SHAKE") {
            let hp = self.param("harvestPosition")?;
            let sc = self.param("shakeScale")?;
            init += &format!(
                "let shakeMask = saturate(1.0-distance({hp}.xyz, (inst.model * vec4f(pos,1)).xyz)/max({sc}.w,0.0001));\n"
            );
        }
        if self.active("HARVEST_SQUEEZE") {
            let hp = self.param("harvestSqueezePosition")?;
            let sc = self.param("harvestSqueezeScale")?;
            init += &format!(
                "let squeezeMask = saturate(({sc}.y-distance({hp}, (inst.model * vec4f(pos,1)).xyz))/max({sc}.z,0.0001));\n"
            );
        }
        if self.active("HIDE_UV_SHIFT") || self.active("HIDE_ALPHA") {
            init += &format!("out.sections = {};\n", self.param("hideSectionStates")?);
        }
        if self.active("MERGE_CHILDREN_HIDE_BY_INDEX") {
            let index = self.param("hideByIndex")?;
            let op = tokens(&self.block("VS_END"))
                .windows(3)
                .find(|w| w[2] == "getMergeChildrenObjectDataIndexAsFloat")
                .and_then(|w| match w[1] {
                    ">" => Some(">"),
                    "<" => Some("<"),
                    ">=" => Some(">="),
                    "<=" => Some("<="),
                    _ => None,
                })
                .ok_or(t!("VS_END: comparison missing"))?;
            self.emit(
                "VS_END",
                format!(
                    "if {index}.x {op} 32767.0*in.generic {{ out.clip = vec4f(-1e6,-1e6,-1e6,1); }}"
                ),
            );
        }
        if self.active("VERTEX_ANIMATION_TEXTURE") {
            let map = self.map("animationArray")?;
            self.helper("quaternionRotate")?;
            let time = self.param("scrollPos")?;
            let previous = self.param("prevScrollPos")?;
            let hide = self.param("hidePieces")?;
            init += &format!(
                "let anim = gsl_animation({map}, in.generic, select({time},{previous},cam.weather.w==3.0));
                pos = gsl_ID_quaternionRotate(anim.q,pos) + anim.p;
                norm = gsl_ID_quaternionRotate(anim.q,norm);
                tangent = gsl_ID_quaternionRotate(anim.q,tangent);
                if {hide} > 0.0 {{ out.gsl0.x = saturate(-1.0 + 2.0*{hide} + anim.index)*4.0; }}"
            );
            self.emit("GET_POSITION_VS", init);
            let discard = "if round(in.gsl0.x) > f32((u32(in.clip.x) + 2u*u32(in.clip.y) + 1u) & 3u) { discard; }";
            for stage in ["ALPHA_FS", "SHADOW_ALPHA"] {
                self.emit(stage, discard.into())
            }
            return Ok(());
        }
        // GIANTS verwendet kamerarelative Matrizen. Die Translation in Better GE ist schon absolut.
        let mut code = Vec::new();
        let mut t = body;
        while !t.is_empty() {
            if t.starts_with(&["float3", "mObjPos", "="]) {
                let count = t
                    .iter()
                    .position(|&s| s == ";")
                    .ok_or(t!("mObjPos without end"))?
                    + 1;
                t = &t[count..];
                init += "let v_mObjPos = inst.model[3].xyz;\n";
                locals.push(("mObjPos".into(), "vec3f"));
            } else if t[0] == "return" {
                code.extend(["positionResult", "="]);
                t = &t[1..];
            } else {
                code.push(t[0]);
                t = &t[1..];
            }
        }
        locals.push(("positionResult".into(), "vec3f"));
        let translated = self
            .translate(&code, locals, false)?
            .replace("v_positionResult", "pos");
        self.emit("GET_POSITION_VS", init + &translated);
        Ok(())
    }
}

impl Compiler<'_> {
    fn assignment(&mut self, src: &str, name: &str) -> Result<String, String> {
        let t = tokens(src);
        let start = t
            .windows(2)
            .position(|w| w == [name, "="])
            .ok_or_else(|| t!("{name} missing"))?
            + 2;
        let end = t[start..]
            .iter()
            .position(|&x| x == ";")
            .ok_or(t!("Assignment without end"))?;
        self.translate(&t[start..start + end], vec![], false)
    }

    fn fragment(&mut self) -> Result<(), String> {
        let start = self.block("START_FS");
        let mut pre = String::new();
        if self.active("HIDE_UV_SHIFT") || self.active("HIDE_ALPHA") {
            let (_, rest) = start
                .split_once("float sectionIndex")
                .ok_or(t!("START_FS: sectionIndex missing"))?;
            let src = format!(
                "float sectionIndex{}",
                rest.replace("instance.hideSectionStates", "instanceState")
            );
            let body = self.translate(&tokens(&src), vec![], false)?;
            pre += &body;
            if self.active("HIDE_ALPHA") {
                let alpha = self.block("ALPHA_FS");
                let line = alpha
                    .lines()
                    .find(|s| s.contains("hideIsInArea"))
                    .ok_or(t!("HIDE_ALPHA without mask"))?;
                let hide = self.translate(
                    &tokens(line),
                    vec![
                        ("alpha".into(), "f32"),
                        ("hideIsInArea".into(), "f32"),
                        ("hideSectionState".into(), "f32"),
                    ],
                    false,
                )?;
                pre += &format!(
                    "var v_alpha = 1.0; {hide} if v_alpha <= 0.0 {{discard;}} sectionAlpha = v_alpha;"
                );
            }
            self.emit("SHADOW_ALPHA", pre.replace("sectionAlpha = v_alpha;", ""));
        }
        if self.active("CUSTOM_PARALLAX") {
            self.helper("fixDDSCompressionHeightMap")?;
            let id = self.map("mParallaxMap")?;
            pre+=&format!("if tex_on && {id} != 0u {{
                let eye = normalize(cam.position.xyz-in.world_pos);
                let tangent = normalize(in.tangent.xyz + vec3f(1e-8));
                let bitangent = cross(normalize(in.normal),tangent)*in.tangent.w;
                let front = saturate(abs(dot(eye,normalize(in.normal))));
                // Wie bgParallaxHit in base.gsl: Höhe 1 bis 0 in groben Schritten, danach Halbierung.
                let ray = vec2f(dot(eye,tangent),dot(eye,bitangent))*(mat.pbr.w*0.07/(front+0.3));
                let steps = mix(24.0,6.0,front);
                var above = 1.0;
                var below = 1.0;
                for (var i = 0u; i <= 24u; i++) {{
                    below = max(1.0-f32(i)/steps,0.0);
                    if gsl_ID_fixDDSCompressionHeightMap(sample_tex({id},uv+ray*(below-0.5),ddx,ddy).x) >= below {{break;}}
                    above = below;
                }}
                for (var i = 0u; i < 5u; i++) {{
                    let middle = 0.5*(above+below);
                    if gsl_ID_fixDDSCompressionHeightMap(sample_tex({id},uv+ray*(middle-0.5),ddx,ddy).x) < middle {{above = middle;}} else {{below = middle;}}
                }}
                uv += ray*(below-0.5);
            }}");
        }
        self.emit("START_FS", pre);
        let mut samples = String::new();
        if self.active("NORMAL_UV1") {
            samples += "if tex_on && mat.textures.y != 0u {surf.normal = sample_tex(mat.textures.y,normal_uv,uv1_dx,uv1_dy);}";
        }
        let mut diffuse = String::new();
        if self.active("ROCK_DETAIL") {
            self.helper("getMossMask")?;
            let level = self.param("mossLevel")?;
            let normal = self.param("isMossNormal")?;
            let moss_uv = projection_scale(&start, "mMossDetail")?;
            let normal_uv = projection_scale(&start, "mNormalDetail")?;
            let moss = self.map("mMossDetail")?;
            let detail = self.map("mNormalDetail")?;
            samples += &format!(
                "if tex_on && {moss} != 0u && {detail} != 0u {{
                gMossMask = gsl_ID_getMossMask(normalize(in.normal),{level});
                gNormalMapDetail = sample_tex({detail},projected*{normal_uv},px*{normal_uv},py*{normal_uv}).rgb;
                gMossMapDetail = sample_tex({moss},projected*{moss_uv},px*{moss_uv},py*{moss_uv}).rgb;
                var xy = surf.normal.xy + gNormalMapDetail.xy - 0.5;
                if {normal} > 0.005 {{xy = mix(xy,gNormalMapDetail.xy,gMossMask*{normal});}}
                surf.normal = vec4f(xy,surf.normal.zw);
            }}"
            );
            self.emit(
                "FINAL_POS_FS",
                "if cam.weather.w == 1.0 {c = vec3f(gMossMask);}".into(),
            );
        }
        if self.active("TERRAIN_VT") {
            self.program.terrain = true;
            let height = self.param("heightMask")?;
            self.emit(
                "GROUND_INPUT",
                format!("worldPos.y += {height}; sampleGround = true;"),
            );
            self.emit(
                "FINAL_POS_FS",
                "if cam.weather.w == 2.0 {c = vec3f(terrainMask);}".into(),
            );
        }
        let fs = self.block("POST_DIFFUSE_COLOR_FS");
        if fs.is_empty() {
            return Err(t!("POST_DIFFUSE_COLOR_FS missing").into());
        }
        if start.contains("gIsSnowing") {
            let scale = self.param("snowScale")?;
            let wet = self.param("wetnessScale")?;
            let spec = self.map("mSnowSpecular")?;
            let drops = self.map("waterDroplets")?;
            self.helper("makeWetNormal")?;
            let snow_color = self.assignment(&start, "gSnowDiffuse")?;
            let snow_uv = projection_scale(&start, "mSnowSpecular")?;
            let drop_uv = projection_scale(&start, "waterDroplets")?;
            samples += &format!(
                "gSnowDiffuse = {snow_color};\n                snowActive = cam.weather.y > 0.001 && {scale} > 0.0 && uv.x > 0.0;
                if tex_on && {spec} != 0u && (snowActive || {}) {{
                    gSnowSpecular = sample_tex({spec}, projected*{snow_uv},px*{snow_uv},py*{snow_uv}).rgb;
                }}
                if mat.textures.z != 0u && tex_on {{snowGradient = surf.gloss.a;}}
                if uv.x > 0.0 {{wet = cam.weather.z*{wet};}}
                if tex_on && wet>0.0 && {drops} != 0u {{
                    let drops = sample_tex({drops},projected*{drop_uv},px*{drop_uv},py*{drop_uv}).xy;
                    surf.normal = vec4f(gsl_ID_makeWetNormal(surf.normal.xyz-0.5,drops,wet)+0.5,surf.normal.w);
                }}",
                self.active("ROCK_DETAIL")
            );
            if self.active("CUSTOM_SNOWMASK") {
                let mask = self.map("mCustomSnowMask")?;
                samples += &format!(
                    "if tex_on && {mask} != 0u {{snowGradient *= sample_tex({mask},uv,ddx,ddy).r;}}"
                );
            }
        }
        self.emit("GET_UNNORMALIZED_TANGENT_SPACE_NORMAL_FS", samples);
        let mut both = fs;
        both.push_str(&self.block("POST_GLOSS_COLOR_FS"));
        let translated = self.translate(&tokens(&both), vec![], false)?;
        diffuse += &translated;
        if self.program.terrain {
            diffuse += "terrainMask = v_terrainHeightMask;";
        }
        if start.contains("gIsWetActivated") {
            let shine = self.param("wetShininess")?;
            let porosity = self.param("porosityBySmoothness")?;
            diffuse += &format!(
                "if wet>0.0 {{
                // Wie bgWetDiffuse und bgWetRoughness in base.gsl
                let porosity = {porosity}.x + roughness*{porosity}.y*(1.0-gSnowMask);
                diffuseColor *= 1.0-0.75*wet*(1.0-metalness)*saturate(porosity);
                let film = mix(0.1,0.4,porosity)+mix(-0.4,0.4,roughness*(1.0-{shine}));
                roughness = mix(roughness,min(max(film,0.1),roughness),wet);
            }}"
            );
        }
        if self.active("ALPHA_BLENDED") {
            diffuse += "base.a = mix(base.a,1.0,gSnowMask);";
            if self.active("DECAL_RENDER") {
                diffuse += "metalness *= base.a; roughness = mix(1.0,roughness,base.a);";
            }
        }
        self.emit("POST_DIFFUSE_COLOR_FS", diffuse);
        Ok(())
    }
}

fn projection_scale(src: &str, texture: &str) -> Result<f32, String> {
    let t = tokens(src);
    let scale = t
        .windows(9)
        .find(|w| w[0] == "tex2DSample" && w[2] == texture && w[7] == "*" && w[8] == "uvs")
        .and_then(|w| w[6].parse::<f32>().ok())
        .filter(|v| v.is_finite());
    scale.ok_or_else(|| t!("UV projection {texture}"))
}

const FRAGMENT_INPUTS: &str = r#"
    var sectionAlpha = 1.0;
    var gMossMask = 0.0;
    var gMossMapDetail = vec3f(0.0);
    var gNormalMapDetail = vec3f(0.5,0.5,1.0);
    var gSnowSpecular = vec3f(0.0,1.0,0.0);
    var gSnowDiffuse = vec3f(0.0);
    var gSnowMask = 0.0;
    var snowActive = false;
    var snowGradient = 1.0;
    var wet = 0.0;
    var terrainMask = 0.0;
    let anLocal = abs(in.local_normal);
    let xMajor = anLocal.x > max(anLocal.y,anLocal.z);
    let yMajor = anLocal.y > anLocal.z;
    let projected = select(select(in.local_pos.xy,in.local_pos.zx,yMajor),in.local_pos.zy,xMajor);
    let px = select(select(local_dx.xy,local_dx.zx,yMajor),local_dx.zy,xMajor);
    let py = select(select(local_dy.xy,local_dy.zx,yMajor),local_dy.zy,xMajor);
"#;
const PBR_INPUTS: &str = r#"
    let facing = max(dot(n,normalize(cam.position.xyz - in.world_pos)), 0.0);
    let glossOn = tex_on && mat.textures.z != 0u;
    var roughness = 1.0-select(mat.pbr.x,surf.gloss.r,glossOn);
    var bakedAO = select(mat.pbr.z,surf.gloss.g,glossOn);
    var metalness = select(mat.pbr.y,surf.gloss.b,glossOn);
"#;

pub(crate) fn mesh_source(bindless: bool, programs: &[Arc<Program>], terrain: bool) -> String {
    let mut source = crate::shaders::mesh(bindless);
    if programs.is_empty() {
        return source;
    }
    let mut helpers = BUILTINS.to_string();
    // Eine Funktion und einen gemeinsamen Block pro unterschiedlichem Quelltext.
    // Das vermeidet insbesondere Dutzende Kopien der Schnee- und Terrainberechnungen in FXC.
    use std::collections::BTreeMap;
    let mut functions = BTreeMap::<String, String>::new();
    let mut stages = BTreeMap::<&str, BTreeMap<String, Vec<String>>>::new();
    for (idx, p) in programs.iter().enumerate() {
        let mut names = Vec::<(String, String)>::new();
        // Hilfsfunktionen stehen in Abhängigkeitsreihenfolge.
        for def in p.helpers.split("fn ").skip(1) {
            let (name, rest) = def.split_once('(').unwrap();
            let mut body = rest.to_string();
            for (from, to) in &names {
                body = body.replace(from, to);
            }
            let next = format!("gsl_fn_{}", functions.len());
            let actual = functions.entry(body.clone()).or_insert_with(|| {
                helpers += &format!("fn {next}({body}");
                next
            });
            names.push((format!("{name} ("), format!("{actual}(")));
            names.push((format!("{name}("), format!("{actual}(")));
        }
        for (stage, body) in &p.stages {
            let mut body = body.clone();
            for (from, to) in &names {
                body = body.replace(from, to);
            }
            stages
                .entry(stage)
                .or_default()
                .entry(body)
                .or_default()
                .push(format!("{}u", idx + 1));
        }
    }
    source=source.replace("    // PLACEABLE_MATERIAL","    let mat = materials[inst.params.x];")
        .replace("    // START_FS",&format!("{FRAGMENT_INPUTS}\n    // START_FS"))
        .replace("    // POST_DIFFUSE_COLOR_FS",&format!("{PBR_INPUTS}\n    // POST_DIFFUSE_COLOR_FS"))
        .replace("    // POST_GLOSS_COLOR_FS","if mat.gsl.x != 0u { lit_mat.pbr = vec4f(1.0-roughness,metalness,bakedAO,mat.pbr.w); surf.gloss = vec4f(1.0-roughness,bakedAO,metalness,surf.gloss.a); }")
        .replace("    let base = surf.base;","    surf.base.a *= sectionAlpha; var base = surf.base;")
        .replace("    // SHADOW_ALPHA","    var uv = in.uv;\n    // SHADOW_ALPHA")
        .replace("shadow_alpha(mat, in.uv,","shadow_alpha(mat, uv,");
    if programs.iter().any(|p| p.terrain) {
        source = source.replace(
            "    // POST_DIFFUSE_COLOR_FS",
            "var terrainHeight = 0.0;
    var worldPos = in.world_pos;
    var sampleGround = false;
    var groundSample: GslGround;
    // GROUND_INPUT
    if sampleGround { groundSample = gsl_ground(worldPos,dpx,dpy); }
    // POST_DIFFUSE_COLOR_FS",
        );
    }
    for (stage, groups) in stages {
        let mut code = String::from("switch mat.gsl.x {\n");
        for (body, ids) in groups {
            code += &format!("case {}: {{ {body} }}\n", ids.join(","));
        }
        code += "default: {} }\n";
        let marker = format!("    // {stage}");
        assert!(
            source.contains(&marker),
            "Missing shader insertion point {stage}"
        );
        source = source.replace(&marker, &code);
    }
    if programs.iter().any(|p| p.terrain) {
        helpers += &ground_source(terrain && bindless)
    }
    if programs
        .iter()
        .any(|p| p.generic.is_none() && p.maps.iter().any(|m| m == "animationArray"))
    {
        helpers += &animation_source(bindless)
    }
    let generic: Vec<(usize, &crate::gslc::Generic)> =
        programs.iter().enumerate().filter_map(|(i, p)| p.generic.as_ref().map(|g| (i, g))).collect();
    if !generic.is_empty() {
        let a = crate::gslc::assemble(&generic, bindless);
        source = source
            .replace("    // GSL_VERTEX", &a.vertex)
            .replace("    // GSL_FRAGMENT_OPAQUE", &a.opaque)
            .replace("    // GSL_FRAGMENT_BLEND", &a.blend)
            .replace("    // GSL_SHADOW", &a.shadow)
            .replace("    // GSL_VARYINGS", "    @location(6) gsl1: vec4f,");
        helpers += &a.code;
        // Texturzugriffe der GSL-Programme berechnen Ableitungen im Verteiler (Material je Dreieck einheitlich).
        source = format!("diagnostic(off, derivative_uniformity);
{source}");
    }
    source + &helpers
}

pub fn compile(
    xml: &ShaderXml,
    r: &ResolvedShader,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Arc<Program>, String> {
    if !r.variation_known {
        return Err(t!("Unknown variant").into());
    }
    xml.lod_levels.first().ok_or(t!("LodLevel missing"))?;
    let mut defines = r.config_defines.clone();
    defines.push("BETTER_GE_HIGH".into());
    let mut c = Compiler {
        xml,
        resolved: r,
        library: String::new(),
        defines,
        expanding: vec![],
        program: Program {
            disk_key: None,
            stages: Default::default(),
            helpers: String::new(),
            terrain: false,
            scene: false,
            cutout: r.has_define("HIDE_ALPHA") || r.has_define("VERTEX_ANIMATION_TEXTURE"),
            parameters: vec![],
            maps: vec![],
            alpha_test: crate::gslc::AlphaTest::Always,
            omitted: vec![],
            generic: None,
        },
    };
    for section in ["LIB_FUNCTION", "LIB_FUNCTION_FS"] {
        for line in c.block(section).lines() {
            if let Some(path) = line.trim().strip_prefix("#include") {
                let path = path.trim().trim_matches('"');
                c.library += &shader_xml::strip_comments(&read(path)?);
            } else {
                c.library += line
            }
            c.library.push('\n');
        }
    }
    // Gemeinsame Parameter belegen in allen Varianten dieselben Slots.
    for p in &r.parameters {
        if p.group == "base" {
            slot(&mut c.program.parameters, &p.name, 16)?;
        }
    }
    for m in &r.maps {
        if m.group == "base" {
            slot(&mut c.program.maps, &m.name, 8)?;
        }
    }
    c.vertex()?;
    c.fragment()?;
    let p = Arc::new(c.program);
    validate(&mesh_source(true, std::slice::from_ref(&p), p.terrain))?;
    Ok(p)
}

fn validate(source: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(source))?;
    // Der Schattenpass bindet aus Gruppe 0 nur Kamera, Instanzen und Sichtbarkeit.
    for (i, _) in module.entry_points.iter().enumerate().filter(|(_, e)| e.name == "fs_shadow_cutout") {
        let used = info.get_entry_point(i);
        for (h, v) in module.global_variables.iter() {
            if !used[h].is_empty() && v.binding.as_ref().is_some_and(|b| b.group == 2 || b.group == 0 && b.binding > 2) {
                return Err(t!("{} not bound in the shadow pass", v.name.as_deref().unwrap_or(t!("Resource"))));
            }
        }
    }
    Ok(())
}

fn ground_source(enabled: bool) -> String {
    let mut source = String::from(
        "struct GslGround { height:f32, displacement:f32, color:vec3f, normal:vec3f, roughness:f32 };\n",
    );
    if !enabled {
        return source
            + "fn gsl_ground(w:vec3f,dx:vec3f,dy:vec3f)->GslGround {return GslGround(w.y-10000.0,0.0,vec3f(0),vec3f(0,1,0),1.0);}\n";
    }
    let terrain = include_str!("shaders/terrain.wgsl");
    let (params, rest) = terrain.split_once("@vertex").unwrap();
    let detail = &rest[rest.find("struct Detail").unwrap()..rest.find("@fragment").unwrap()];
    source += &params.replace("@group(1)", "@group(2)");
    source += "const LAYER_TEXTURES: bool = true;\n";
    source += &detail.replace("layer_tex(", "sample_tex(");
    source
        + r#"
fn gsl_ground(w:vec3f,dx:vec3f,dy:vec3f)->GslGround {
    let a=terr.model[0].xyz; let b=terr.model[2].xyz;
    let inv=mat2x3f(a/max(dot(a,a),1e-8),b/max(dot(b,b),1e-8));
    let p=(w-terr.model[3].xyz)*inv;
    let ext=(terr.dims.xy-1.0)*terr.dims.w;
    let t=(p+ext*0.5)/terr.dims.w;
    let ex=vec2f(1,0); let ez=vec2f(0,1);
    let h=terrain_surface(clamp(t,vec2f(0),terr.dims.xy-1.0));
    let n=vec3f(terrain_bilinear(t-ex)-terrain_bilinear(t+ex),2.0*terr.dims.w,terrain_bilinear(t-ez)-terrain_bilinear(t+ez));
    let sample=terrain_sample(w,normalize((terr.model*vec4f(n,0)).xyz),p,dx*inv,dy*inv);
    let world=terr.model*vec4f(p.x,h,p.y,1);
    var disp=0.0;
    let fade=displacement_fade(world.xyz);
    if fade>0.0 {disp=total_displacement(p)*fade*terr.model[1].y;}
    return GslGround(world.y,disp,sample.color,sample.normal,sample.rough);
}
"#
}

fn animation_source(bindless: bool) -> String {
    let mut src = String::from(
        r#"
struct GslAnim {p:vec3f,q:vec4f,index:f32};
fn gsl_animation(id:u32,g:f32,t:f32)->GslAnim {
    var a=GslAnim(vec3f(0),vec4f(0,0,0,1),0.0);
"#,
    );
    if bindless {
        src += r#"
    if id != 0u {
        let size=vec2f(textureDimensions(textures[id],0));
        let rows=max(size.y*0.5,1.0);
        let row=clamp(round(g*32767.0),0.0,rows-1.0);
        let uv=vec2f(saturate(t)*(size.x-1.0)+0.5,row+0.5)/size;
        a.p=textureSampleLevel(textures[id],tex_sampler,uv,0.0).xyz;
        a.q=textureSampleLevel(textures[id],tex_sampler,uv+vec2f(0,0.5),0.0);
        a.index=row/max(rows-1.0,1.0);
    }
"#
    }
    src + "return a;}\n"
}

pub fn validate_programs(programs: &[Arc<Program>]) -> Result<(), String> {
    for (bindless, terrain) in [(true, true), (true, false), (false, false)] {
        validate(&mesh_source(bindless, programs, terrain))?;
    }
    Ok(())
}
