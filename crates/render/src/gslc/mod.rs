//! Allgemeine Übersetzung von GIANTS-Custom-Shadern (GSL) nach WGSL.
//!
//! Anders als die Placeable-Übersetzung in [`crate::gsl`] erkennt dieser Konverter keine Muster, sondern parst die
//! CodeInjections und Includes der Shader-XML vollständig (Präprozessor, Ausdrücke, Funktionen) und übersetzt sie
//! typgeprüft. Better GE stellt dazu die Engine-Seite bereit: Strukturen (`VS_INPUT`, `FS_GLOBALS`, …), Einfügepunkte
//! des Basisshaders, Texturzugriffe und Beleuchtung (`shaders/gsl_host.wgsl`). Ändert sich die XML oder ein Include,
//! ergibt das Neuladen ein neues Programm ohne neuen Build. Nicht unterstützte Syntax, Einfügepunkte oder
//! Engine-Funktionen melden den Grund; das Material nutzt dann die Standardvorschau.
pub(crate) mod emit;
pub(crate) mod syntax;

use assets::shader_xml::{self, ResolvedShader, ShaderXml};
use emit::{Emitter, Host, Sc, Scope, Ty, E, F1, F2, F3, F4};
use std::collections::HashMap;
use std::sync::Arc;
use syntax::{lex, Field, Parser};

/// Material-Texturen der i3d, aus denen die Engine Defines setzt (`ALBEDO_MAP`, `NORMAL_MAP`, …).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MaterialInput {
    pub albedo: bool,
    pub normal: bool,
    pub gloss: bool,
    pub emissive: bool,
}

/// Übersetztes Programm: WGSL-Bausteine mit programmlokalen Namen (siehe [`assemble`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Generic {
    pub(crate) items: Vec<(String, String)>,
    /// `gsl_shadow_alpha` vorhanden (Ausschnitt im Schattenpass).
    pub(crate) shadow: bool,
    /// `ALPHA_BLENDED`: nur im Blend-Pass, sonst nur in den deckenden Pässen.
    pub(crate) blended: bool,
}

/// Größte Zahl an Parameter-Slots (vec4) bzw. Custom-Maps je Material (`Material.gsl_params`/`gsl_maps`).
pub const MAX_PARAMS: usize = 24;
pub const MAX_MAPS: usize = 12;

/// Einfügepunkte ohne Entsprechung im Editor (Bewegungsunschärfe, Bildschirmraum-Spiegelungen, Mip-Debug).
const IGNORED: [&str; 7] = [
    "GET_PREV_POSITION_VS",
    "POST_GET_WORLD_POSE_VS",
    "CALC_SHOW_MIP_LEVELS_FS",
    "GET_ENV_MAP_COLOR_FS",
    "SCREEN_SPACE_REFLECTIONS_CLEAR_COAT_THRESHOLD",
    "SCREEN_SPACE_REFLECTIONS_CLEAR_COAT_EXPORT",
    "SCREEN_SPACE_REFLECTIONS_BASE_LAYER_EXPORT",
];

/// Unterstützte Einfügepunkte in der Reihenfolge, in der der Basisshader sie einsetzt.
const SUPPORTED: [&str; 28] = [
    "CONFIG_DEFINES",
    "VS_INPUT",
    "OBJECT_PARAMETERS",
    "VS_OUTPUT",
    "SAMPLERS",
    "FS_GLOBALS",
    "LIB_FUNCTION",
    "LIB_FUNCTION_VS",
    "FILL_VERTEX_INPUT_VS",
    "GET_POSITION_VS",
    "GET_NORMAL_VS",
    "GET_TANGENT_VS",
    "GET_BITANGENT_VS",
    "POST_SET_TEXCOORDS_VS",
    "VS_END",
    "LIB_FUNCTION_FS",
    "START_FS",
    "GET_UNNORMALIZED_TANGENT_SPACE_NORMAL_FS",
    "GET_TANGENT_SPACE_NORMAL_FS",
    "POST_DIFFUSE_COLOR_FS",
    "POST_GLOSS_COLOR_FS",
    "POST_MATERIAL_PROPERTIES_FS",
    "POST_CLEAR_COAT_FS",
    "ALPHA_FS",
    "EMISSIVE_FS",
    "GET_LIGHTING_POST_SHADING_ANGLES_FS",
    "POST_GET_SPECULAR_SHADING_FS",
    "FINAL_POS_FS",
];

// ---------------------------------------------------------------------------------------------------------
// Präprozessor

struct Pre<'a> {
    defines: Vec<String>,
    macros: HashMap<String, String>,
    read: &'a dyn Fn(&str) -> Result<String, String>,
    depth: usize,
}

impl Pre<'_> {
    fn run(&mut self, code: &str) -> Result<String, String> {
        let code = shader_xml::strip_comments(code).replace("\\\r\n", " ").replace("\\\n", " ");
        let mut out = String::new();
        // (aktiv, Zweig genommen, Eltern aktiv)
        let mut stack: Vec<(bool, bool, bool)> = Vec::new();
        for line in code.lines() {
            let active = stack.last().is_none_or(|s| s.0);
            let l = line.trim();
            let Some(d) = l.strip_prefix('#') else {
                if active {
                    out += &self.expand(line, 0)?;
                    out.push('\n');
                }
                continue;
            };
            let d = d.trim_start();
            let (kw, rest) = d.split_once(char::is_whitespace).map_or((d, ""), |(a, b)| (a, b.trim()));
            match kw {
                "if" | "ifdef" | "ifndef" => {
                    let c = active
                        && match kw {
                            "ifdef" => self.defines.iter().any(|x| x == rest),
                            "ifndef" => !self.defines.iter().any(|x| x == rest),
                            _ => self.condition(rest)?,
                        };
                    stack.push((active && c, c, active));
                }
                "elif" => {
                    let top = *stack.last().ok_or("#elif ohne #if")?;
                    let c = !top.1 && top.2 && self.condition(rest)?;
                    let t = stack.last_mut().unwrap();
                    t.0 = t.2 && c;
                    t.1 |= c;
                }
                "else" => {
                    let t = stack.last_mut().ok_or("#else ohne #if")?;
                    t.0 = t.2 && !t.1;
                    t.1 = true;
                }
                "endif" => {
                    stack.pop().ok_or("#endif ohne #if")?;
                }
                _ if !active => {}
                "define" => {
                    let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                    if name.is_empty() {
                        return Err(format!("#define {rest}"));
                    }
                    let value = &rest[name.len()..];
                    if value.starts_with('(') {
                        self.macros.insert(name.clone(), "\u{1}".into());
                    } else if !value.trim().is_empty() {
                        self.macros.insert(name.clone(), value.trim().to_string());
                    } else {
                        self.macros.remove(&name);
                    }
                    if !self.defines.contains(&name) {
                        self.defines.push(name);
                    }
                }
                "undef" => {
                    self.defines.retain(|x| x != rest);
                    self.macros.remove(rest);
                }
                "include" => {
                    if self.depth > 8 {
                        return Err("Includes zu tief verschachtelt".into());
                    }
                    let path = rest.trim().trim_matches('"');
                    let text = (self.read)(path)?;
                    self.depth += 1;
                    let r = self.run(&text);
                    self.depth -= 1;
                    out += &r.map_err(|e| format!("{path}: {e}"))?;
                }
                "pragma" | "line" => {}
                _ => return Err(format!("Direktive #{kw} nicht unterstützt")),
            }
        }
        Ok(out)
    }

    /// Objektartige Makros ersetzen.
    fn expand(&self, line: &str, depth: usize) -> Result<String, String> {
        if depth > 8 {
            return Err("Makro-Rekursion".into());
        }
        let mut out = String::with_capacity(line.len());
        let mut changed = false;
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let c = b[i] as char;
            if c.is_ascii_alphabetic() || c == '_' {
                let s = i;
                while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let word = &line[s..i];
                match self.macros.get(word) {
                    Some(v) if v == "\u{1}" => return Err(format!("Funktionsmakro {word} nicht unterstützt")),
                    Some(v) => {
                        out += v;
                        changed = true;
                    }
                    None => out += word,
                }
            } else if c.is_ascii_digit() {
                let s = i;
                while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'.' || b[i] == b'_') {
                    i += 1;
                }
                out += &line[s..i];
            } else {
                out.push(c);
                i += c.len_utf8().max(1);
                if c.len_utf8() > 1 {
                    // Nicht-ASCII (Kommentarreste): Bytes 1:1 übernehmen
                    out.pop();
                    let ch = line[i - c.len_utf8()..].chars().next().unwrap_or(' ');
                    out.push(ch);
                }
            }
        }
        if changed { self.expand(&out, depth + 1) } else { Ok(out) }
    }

    fn condition(&self, expr: &str) -> Result<bool, String> {
        let t = lex(expr)?;
        let mut c = Cond { t: &t, i: 0, pre: self };
        let v = c.or()?;
        if c.i != t.len() {
            return Err(format!("#if {expr}"));
        }
        Ok(v != 0)
    }
}

/// `#if`-Ausdrücke: `defined`, `!`, `&&`, `||`, Vergleiche, Zahlen und Makros (`GPU_PROFILE` = hoch).
struct Cond<'a> {
    t: &'a [syntax::Tok],
    i: usize,
    pre: &'a Pre<'a>,
}

impl Cond<'_> {
    fn punct(&self, p: &str) -> bool {
        matches!(self.t.get(self.i), Some(syntax::Tok::Punct(q)) if *q == p)
    }

    fn or(&mut self) -> Result<i64, String> {
        let mut v = self.and()?;
        while self.punct("||") {
            self.i += 1;
            let r = self.and()?;
            v = ((v != 0) || (r != 0)) as i64;
        }
        Ok(v)
    }

    fn and(&mut self) -> Result<i64, String> {
        let mut v = self.cmp()?;
        while self.punct("&&") {
            self.i += 1;
            let r = self.cmp()?;
            v = ((v != 0) && (r != 0)) as i64;
        }
        Ok(v)
    }

    fn cmp(&mut self) -> Result<i64, String> {
        let a = self.unary()?;
        for op in ["==", "!=", "<=", ">=", "<", ">"] {
            if self.punct(op) {
                self.i += 1;
                let b = self.unary()?;
                return Ok(match op {
                    "==" => a == b,
                    "!=" => a != b,
                    "<=" => a <= b,
                    ">=" => a >= b,
                    "<" => a < b,
                    _ => a > b,
                } as i64);
            }
        }
        Ok(a)
    }

    fn unary(&mut self) -> Result<i64, String> {
        use syntax::Tok;
        match self.t.get(self.i).cloned() {
            Some(Tok::Punct("!")) => {
                self.i += 1;
                Ok((self.unary()? == 0) as i64)
            }
            Some(Tok::Punct("(")) => {
                self.i += 1;
                let v = self.or()?;
                if !self.punct(")") {
                    return Err("')' fehlt".into());
                }
                self.i += 1;
                Ok(v)
            }
            Some(Tok::Ident(s)) if s == "defined" => {
                self.i += 1;
                let paren = self.punct("(");
                if paren {
                    self.i += 1;
                }
                let Some(Tok::Ident(name)) = self.t.get(self.i).cloned() else { return Err("defined ohne Namen".into()) };
                self.i += 1;
                if paren {
                    if !self.punct(")") {
                        return Err("')' fehlt".into());
                    }
                    self.i += 1;
                }
                Ok(self.pre.defines.contains(&name) as i64)
            }
            Some(Tok::Ident(s)) => {
                self.i += 1;
                Ok(match s.as_str() {
                    "GPU_PROFILE_LOW" => 0,
                    "GPU_PROFILE_MEDIUM" => 1,
                    "GPU_PROFILE_HIGH" | "GPU_PROFILE" => 2,
                    "GPU_PROFILE_VERY_HIGH" => 3,
                    _ => self.pre.macros.get(&s).and_then(|v| v.trim().parse().ok()).unwrap_or(0),
                })
            }
            Some(Tok::Num { text, .. }) => {
                self.i += 1;
                Ok(text.parse::<f64>().map_err(|_| format!("Zahl {text}"))? as i64)
            }
            _ => Err("#if-Ausdruck unvollständig".into()),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Engine-Seite

const ENGINE_MAPS: [&str; 4] = ["baseMap", "normalMap", "glossMap", "emissiveMap"];

struct GHost<'a> {
    /// WGSL-Struktur → (GSL-Feld, WGSL-Feld, Typ).
    structs: HashMap<String, Vec<(String, String, Ty)>>,
    /// Übersetzung für den Vertex-Shader (`ObjectParameters` je Stufe nur mit den gelesenen Feldern).
    vertex: bool,
    resolved: &'a ResolvedShader,
    xml: &'a ShaderXml,
    /// Belegte Custom-Map-Slots (Name), Reihenfolge = `gsl_maps`.
    maps: Vec<String>,
}

impl GHost<'_> {
    fn texture(&mut self, name: &str) -> Option<Result<E, String>> {
        if let Some(k) = ENGINE_MAPS.iter().position(|m| *m == name) {
            return Some(Ok(E::new(format!("{k}u"), Ty::Tex { array: false })));
        }
        let t = self.xml.texture(name)?;
        let array = t.kind.as_deref().is_some_and(|k| k.eq_ignore_ascii_case("2dArray"));
        let Some(m) = self.resolved.map(name) else {
            return Some(Err(format!("Textur {name} ist in dieser Variante nicht aktiv")));
        };
        if m.file_id.is_none() && m.default_filename.is_none() {
            // Ohne Custommap und ohne defaultFilename ist die Textur ungebunden (liefert 0).
            return Some(Ok(E::new(format!("MISSING:{name}"), Ty::Tex { array })));
        }
        let slot = match self.maps.iter().position(|m| m == name) {
            Some(i) => i,
            None => {
                if self.maps.len() >= MAX_MAPS {
                    return Some(Err(format!("Mehr als {MAX_MAPS} Custom-Maps")));
                }
                self.maps.push(name.to_string());
                self.maps.len() - 1
            }
        };
        Some(Ok(E::new(format!("{}u", 4 + slot), Ty::Tex { array })))
    }
}

fn tex_arg(a: &E) -> Result<(String, bool), String> {
    match a.ty {
        Ty::Tex { array } => Ok((a.s.clone(), array)),
        _ => Err("Textur als erstes Argument erwartet".into()),
    }
}

/// Zugriff auf eine ungebundene Textur: im Pixel-Shader 0 (wie GIANTS), im Vertex-Shader nicht darstellbar
/// (z. B. `trackArray` ohne Datei: alle Glieder fielen in den Ursprung), dann Standardvorschau.
fn missing(name: &str, k: &str, vertex: bool) -> Option<Result<E, String>> {
    let tex = k.strip_prefix("MISSING:")?;
    Some(if vertex {
        Err(format!("Textur {tex} ohne Datei im Vertex-Shader"))
    } else if name == "tex2DSize" {
        Ok(E::new("vec2u(1u)", Ty::Num(Sc::U, 2)))
    } else {
        Ok(E::new("vec4f(0.0)", F4))
    })
}

impl Host for GHost<'_> {
    fn struct_name(&self, gsl: &str) -> Option<String> {
        Some(
            match gsl {
                "VS_INPUT" => "GslVsIn",
                "VS_OUTPUT" => "GslVsOut",
                "FS_INPUT" => "GslFsIn",
                "FS_GLOBALS" => "GslGlobals",
                "ObjectParameters" if self.vertex => "GslObjectVs",
                "ObjectParameters" => "GslObjectFs",
                "PerInstanceParameters" => "Instance",
                _ => return None,
            }
            .into(),
        )
    }

    fn field(&self, strukt: &str, name: &str) -> Option<(String, Ty)> {
        if strukt == "Instance" {
            return matches!(name, "modelMatrix" | "prevModelMatrix").then(|| ("model".to_string(), Ty::Mat(4)));
        }
        self.structs.get(strukt)?.iter().find(|f| f.0 == name).map(|f| (f.1.clone(), f.2.clone()))
    }

    fn global(&mut self, name: &str) -> Option<Result<E, String>> {
        match name {
            "cTime_s" | "cPrevTime_s" => return Some(Ok(E::new("gsl_time()", F1))),
            _ => {}
        }
        if let Some(t) = self.texture(name) {
            return Some(t);
        }
        if name.ends_with("Sampler") || name.ends_with("sampler") || name.starts_with("sampler") {
            return Some(Ok(E::new("0u", Ty::Sampler)));
        }
        None
    }

    fn set_stage(&mut self, vertex: bool) {
        self.vertex = vertex;
    }

    fn call(&mut self, name: &str, args: &[E], vertex: bool) -> Option<Result<E, String>> {
        if name.starts_with("tex2D") {
            if let Some(r) = args.first().and_then(|a| missing(name, &a.s, vertex)) {
                return Some(r);
            }
        }
        let f2 = |e: &E| -> Result<String, String> { coerce_simple(e, &F2) };
        let r = (|| -> Result<Option<E>, String> {
            Ok(Some(match (name, args.len()) {
                ("tex2DSample", 3) | ("tex2DSample", 4) => {
                    let (k, array) = tex_arg(&args[0])?;
                    let uv = f2(&args[2])?;
                    if array {
                        let layer = coerce_simple(args.get(3).ok_or("Ebene fehlt")?, &F1)?;
                        E::new(format!("gsl_sample_array_level({k}, {uv}, {layer}, 0.0)"), F4)
                    } else if vertex {
                        E::new(format!("gsl_sample_level({k}, {uv}, 0.0)"), F4)
                    } else {
                        E::new(format!("gsl_sample({k}, {uv})"), F4)
                    }
                }
                ("tex2DSampleLod", 4) | ("tex2DSampleLod", 5) => {
                    let (k, array) = tex_arg(&args[0])?;
                    let uv = f2(&args[2])?;
                    if array {
                        let layer = coerce_simple(&args[3], &F1)?;
                        let lod = coerce_simple(args.get(4).ok_or("Mip-Stufe fehlt")?, &F1)?;
                        E::new(format!("gsl_sample_array_level({k}, {uv}, {layer}, {lod})"), F4)
                    } else {
                        let lod = coerce_simple(&args[3], &F1)?;
                        E::new(format!("gsl_sample_level({k}, {uv}, {lod})"), F4)
                    }
                }
                ("tex2DFetch", 3) | ("tex2DFetch", 4) => {
                    let (k, array) = tex_arg(&args[0])?;
                    let p = coerce_simple(&args[1], &Ty::Num(Sc::I, 2))?;
                    if array {
                        let layer = coerce_simple(&args[2], &Ty::Num(Sc::I, 1))?;
                        E::new(format!("gsl_fetch_array({k}, {p}, {layer})"), F4)
                    } else {
                        E::new(format!("gsl_fetch({k}, {p})"), F4)
                    }
                }
                ("tex2DSize", 1) | ("tex2DSize", 2) => {
                    let (k, array) = tex_arg(&args[0])?;
                    E::new(format!("gsl_tex_size({k}, {array})"), Ty::Num(Sc::U, 2))
                }
                ("getDefaultTexCoords", 3) => match &args[0].ty {
                    Ty::Struct(s) if s == "GslVsIn" => E::new(format!("{}.texCoords0", args[0].s), F2),
                    Ty::Struct(s) if s == "GslFsIn" => E::new(format!("{}.vs.defaultTexCoords", args[0].s), F2),
                    _ => return Err("getDefaultTexCoords: In erwartet".into()),
                },
                ("convertDefaultTexCoords", 3) => E::new(f2(&args[2])?, F2),
                ("getBitangentSide", 2) => match &args[0].ty {
                    Ty::Struct(s) if s == "GslVsIn" => E::new(format!("{}.tangent.w", args[0].s), F1),
                    Ty::Struct(s) if s == "GslFsIn" => E::new(format!("{}.vs.worldTangent.w", args[0].s), F1),
                    _ => return Err("getBitangentSide: In erwartet".into()),
                },
                _ => return Ok(None),
            }))
        })();
        match r {
            Ok(Some(e)) => Some(Ok(e)),
            Ok(None) => None,
            Err(e) => Some(Err(format!("{name}: {e}"))),
        }
    }
}

/// Umwandlung ohne Emitter (für Engine-Aufrufe): nur Gleichheit, Literale und Kürzen.
fn coerce_simple(e: &E, to: &Ty) -> Result<String, String> {
    if &e.ty == to {
        return Ok(e.s.clone());
    }
    match (&e.ty, to) {
        (Ty::Num(_, n), Ty::Num(sc, m)) if n >= m => {
            let s = if n > m { format!("({}).{}", e.s, &"xyzw"[..*m as usize]) } else { e.s.clone() };
            Ok(format!("{}({s})", Ty::Num(*sc, *m).wgsl()))
        }
        (Ty::Num(_, 1), Ty::Num(sc, m)) => Ok(format!("{}({})", Ty::Num(*sc, *m).wgsl(), e.s)),
        _ => Err(format!("{} statt {}", e.ty.wgsl(), to.wgsl())),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Programm

/// Belegung eines Materialparameters: Slot-Name (`colorScale`, `lightIds[2]`) je vec4-Slot.
type StageObject<'a> = (&'a str, &'a str, &'a [(String, String, Ty)]);

fn param_slots(
    xml: &ShaderXml,
    r: &ResolvedShader,
    fields: &[Field],
    host: &GHost,
    stages: &[StageObject],
) -> Result<(Vec<String>, Vec<(String, String)>), String> {
    let mut slots: Vec<String> = Vec::new();
    let mut bodies: Vec<String> =
        stages.iter().map(|(f, s, _)| format!("fn {f}(m: Material) -> {s} {{\n    var o: {s};\n")).collect();
    for f in fields {
        let ty = emit::parse_type(&f.ty, host)?;
        let Some(p) = xml.parameters.iter().find(|p| p.target == f.name || (p.target.is_empty() && p.name == f.name)) else {
            continue;
        };
        if r.param(&p.name).is_none() {
            continue;
        }
        let comps = |t: &Ty| match t {
            Ty::Num(Sc::F, n) => Ok(*n),
            Ty::Mat(_) | Ty::Num(..) | Ty::Struct(_) | Ty::Array(..) | Ty::Void | Ty::Tex { .. } | Ty::Sampler => {
                Err(format!("Parameter {} mit Typ {}", f.name, f.ty))
            }
        };
        let swz = |n: u8| match n {
            1 => ".x",
            2 => ".xy",
            3 => ".xyz",
            _ => "",
        };
        let mut lines = String::new();
        match f.array {
            None => {
                let n = comps(&ty)?;
                slots.push(p.name.clone());
                lines += &format!("    o.f_{} = m.gsl_params[{}]{};\n", f.name, slots.len() - 1, swz(n));
            }
            Some(count) => {
                let n = comps(&ty)?;
                for i in 0..count {
                    slots.push(format!("{}[{i}]", p.name));
                    lines += &format!("    o.f_{}[{i}] = m.gsl_params[{}]{};\n", f.name, slots.len() - 1, swz(n));
                }
            }
        }
        for ((_, _, used), body) in stages.iter().zip(&mut bodies) {
            if used.iter().any(|u| u.0 == f.name) {
                *body += &lines;
            }
        }
        if slots.len() > MAX_PARAMS {
            return Err(format!("Mehr als {MAX_PARAMS} Parameter-Slots"));
        }
    }
    let fns = stages.iter().zip(bodies).map(|((f, _, _), b)| (f.to_string(), b + "    return o;\n}\n")).collect();
    Ok((slots, fns))
}

fn struct_text(name: &str, fields: &[(String, String, Ty)]) -> String {
    let mut s = format!("struct {name} {{\n");
    for (_, w, t) in fields {
        s += &format!("    {w}: {},\n", t.wgsl());
    }
    if fields.is_empty() {
        s += "    unused: f32,\n";
    }
    s + "};\n"
}

/// Interpolator-Komponenten für eigene `VS_OUTPUT`-Felder (16 interpoliert, 4 flach), siehe `MeshOut`.
const POOL: [&str; 16] = [
    "gsl0.x", "gsl0.y", "gsl0.z", "gsl0.w", "gsl1.x", "gsl1.y", "gsl1.z", "gsl1.w", "local_pos.x", "local_pos.y",
    "local_pos.z", "local_normal.x", "local_normal.y", "local_normal.z", "uv1.x", "uv1.y",
];
const FLAT: [&str; 4] = ["sections.x", "sections.y", "sections.z", "sections.w"];

/// `base.name` kommt im Quelltext vor.
fn member_used(text: &str, base: &str, name: &str) -> bool {
    let t = lex(text).unwrap_or_default();
    t.windows(3).any(|w| {
        matches!((&w[0], &w[1], &w[2]), (syntax::Tok::Ident(a), syntax::Tok::Punct("."), syntax::Tok::Ident(b)) if a == base && b == name)
    })
}

/// Vom Pixel-Shader gelesene Komponenten von `In.vs.<name>` (Bitmaske; alle, wenn ohne Swizzle gelesen).
fn used_components(fs_text: &str, name: &str) -> u8 {
    let t = lex(fs_text).unwrap_or_default();
    let mut mask = 0u8;
    for (i, w) in t.windows(3).enumerate() {
        let (syntax::Tok::Ident(a), syntax::Tok::Punct("."), syntax::Tok::Ident(b)) = (&w[0], &w[1], &w[2]) else { continue };
        if a != "vs" || b != name {
            continue;
        }
        match (t.get(i + 3), t.get(i + 4)) {
            (Some(syntax::Tok::Punct(".")), Some(syntax::Tok::Ident(s)))
                if s.chars().all(|c| "xyzwrgba".contains(c)) && !s.is_empty() && s.len() <= 4 =>
            {
                for c in s.chars() {
                    mask |= 1 << ("xyzwrgba".find(c).unwrap() % 4);
                }
            }
            _ => mask = 0xf,
        }
    }
    mask
}

struct Packing {
    pack: String,
    unpack: String,
}

fn pack_outputs(fields: &[(String, String, Ty)], fs_text: &str) -> Result<Packing, String> {
    let (mut pi, mut fi) = (0, 0);
    let mut pack = String::new();
    let mut unpack = String::new();
    for (gsl, w, t) in fields {
        let Ty::Num(sc, n) = t else { return Err(format!("VS_OUTPUT {gsl}: Typ {}", t.wgsl())) };
        let (sc, n) = (*sc, *n);
        let used = used_components(fs_text, gsl);
        let mut parts = Vec::new();
        for c in 0..n as usize {
            let comp = if n == 1 { String::new() } else { format!(".{}", &"xyzw"[c..c + 1]) };
            if used & (1 << c) == 0 {
                parts.push(match sc {
                    Sc::F => "0.0".to_string(),
                    Sc::I => "0i".into(),
                    Sc::U => "0u".into(),
                    Sc::B => "false".into(),
                });
                continue;
            }
            if sc == Sc::F {
                let slot = POOL.get(pi).ok_or_else(|| format!("Zu viele Interpolatoren für VS_OUTPUT ({gsl})"))?;
                pi += 1;
                pack += &format!("    (*out).{slot} = l_Out.{w}{comp};\n");
                parts.push(format!("in.{slot}"));
            } else {
                let slot = FLAT.get(fi).ok_or_else(|| format!("Zu viele flache Interpolatoren für VS_OUTPUT ({gsl})"))?;
                fi += 1;
                let (p, u) = match sc {
                    Sc::I => (format!("bitcast<f32>(l_Out.{w}{comp})"), format!("bitcast<i32>(in.{slot})")),
                    Sc::U => (format!("bitcast<f32>(l_Out.{w}{comp})"), format!("bitcast<u32>(in.{slot})")),
                    _ => (format!("select(0.0, 1.0, l_Out.{w}{comp})"), format!("(in.{slot} > 0.5)")),
                };
                pack += &format!("    (*out).{slot} = {p};\n");
                parts.push(u);
            }
        }
        unpack += &format!("    l_In.vs.{w} = {}({});\n", t.wgsl(), parts.join(", "));
    }
    Ok(Packing { pack, unpack })
}

/// Übersetzt einen Shader mit der allgemeinen GSL-Übersetzung (zuerst `vehicleShader`).
pub fn compile(
    xml: &ShaderXml,
    r: &ResolvedShader,
    m: MaterialInput,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Arc<crate::gsl::Program>, String> {
    // Unbekannte Variante (z. B. FS22-Namen wie `colorMask` im Basegame): Basisvariante [Hypothese, wie GE].
    let lod = xml.lod_levels.first().ok_or("LodLevel fehlt")?;
    for c in &lod.code_injections {
        if !SUPPORTED.contains(&c.position.as_str()) && !IGNORED.contains(&c.position.as_str()) {
            return Err(format!("Einfügepunkt {} nicht unterstützt", c.position));
        }
    }
    // Defines: Gruppen, Material (Engine), Variante, CONFIG_DEFINES
    let mut defines = r.defines.clone();
    for (on, d) in [(m.albedo, "ALBEDO_MAP"), (m.normal, "NORMAL_MAP"), (m.gloss, "GLOSS_MAP"), (m.emissive, "EMISSIVE_MAP")] {
        if on {
            defines.push(d.into());
        }
    }
    defines.push("SPECULAR".into());
    let mut macros = HashMap::new();
    for map in ["ALBEDO_MAP", "NORMAL_MAP", "GLOSS_MAP", "EMISSIVE_MAP", "SPECULAR_MAP"] {
        macros.insert(format!("{map}_TEXCOORDS"), "In.vs.defaultTexCoords".to_string());
        macros.insert(format!("{map}_SAMPLER"), "standardMaterialSampler".to_string());
    }
    let mut pre = Pre { defines, macros, read, depth: 0 };
    if let Some(code) = r.variation.as_deref().and_then(|v| xml.variation(v)).and_then(|v| v.code.as_deref()) {
        pre.run(code)?;
    }
    let mut blocks: HashMap<&str, String> = HashMap::new();
    for pos in SUPPORTED {
        let text = lod.injection(pos).unwrap_or_default();
        let body = pre.run(text).map_err(|e| format!("{pos}: {e}"))?;
        blocks.insert(pos, body);
    }
    let cutout = pre.defines.iter().any(|d| d == "ALPHA_TESTED");
    let blended = pre.defines.iter().any(|d| d == "ALPHA_BLENDED");
    let has = |d: &str| pre.defines.iter().any(|x| x == d);
    let normal_map = has("NORMAL_MAP");
    let albedo_map = has("ALBEDO_MAP");
    let gloss_map = has("GLOSS_MAP");
    let emissive_map = has("EMISSIVE_MAP");
    let fields = |pos: &str| -> Result<Vec<Field>, String> {
        let t = lex(&blocks[pos]).map_err(|e| format!("{pos}: {e}"))?;
        Parser::new(&t).fields().map_err(|e| format!("{pos}: {e}"))
    };
    let vs_in = fields("VS_INPUT")?;
    let vs_out = fields("VS_OUTPUT")?;
    let globals = fields("FS_GLOBALS")?;
    let object = fields("OBJECT_PARAMETERS")?;

    let mut host = GHost { structs: HashMap::new(), vertex: false, resolved: r, xml, maps: Vec::new() };
    let custom = |fs: &[Field], host: &GHost| -> Result<Vec<(String, String, Ty)>, String> {
        fs.iter()
            .map(|f| {
                let t = emit::parse_type(&f.ty, host)?;
                let t = match f.array {
                    Some(n) => Ty::Array(Box::new(t), n),
                    None => t,
                };
                Ok((f.name.clone(), format!("f_{}", f.name), t))
            })
            .collect()
    };
    let mut vs_in_fields: Vec<(String, String, Ty)> = [
        ("position", F3),
        ("normal", F3),
        ("tangent", F4),
        ("texCoords0", F2),
        ("texCoords1", F2),
        ("texCoords2", F2),
        ("texCoords3", F2),
        ("color", F4),
        ("generic", F1),
    ]
    .into_iter()
    .map(|(n, t)| (n.to_string(), n.to_string(), t))
    .collect();
    vs_in_fields.extend(custom(&vs_in, &host)?);
    let mut vs_out_fields: Vec<(String, String, Ty)> =
        [("defaultTexCoords", F2), ("worldNormal", F3), ("worldTangent", F4), ("worldPosition", F3), ("vertexColor", F4)]
            .into_iter()
            .map(|(n, t)| (n.to_string(), n.to_string(), t))
            .collect();
    let out_custom = custom(&vs_out, &host)?;
    vs_out_fields.extend(out_custom.clone());
    let globals_fields = custom(&globals, &host)?;
    let object_fields = custom(&object, &host)?;
    // Je Stufe nur die gelesenen Parameter, damit Varianten mit gleichem Pixel-Shader denselben Code teilen.
    let stage_text = |vertex: bool| -> String {
        SUPPORTED
            .iter()
            .filter(|p| {
                let fs = p.ends_with("_FS") || **p == "START_FS";
                **p == "LIB_FUNCTION" || (vertex != fs && (p.ends_with("_VS") || p.ends_with("_FS") || **p == "VS_END"))
            })
            .map(|p| blocks[p].as_str())
            .collect::<Vec<_>>()
            .join("
")
    };
    let object_vs: Vec<(String, String, Ty)> =
        object_fields.iter().filter(|f| member_used(&stage_text(true), "object", &f.0)).cloned().collect();
    let object_fs: Vec<(String, String, Ty)> =
        object_fields.iter().filter(|f| member_used(&stage_text(false), "object", &f.0)).cloned().collect();
    let angles: Vec<(String, String, Ty)> = ["L", "V", "R"]
        .iter()
        .map(|n| (n.to_string(), n.to_string(), F3))
        .chain(["NdotL", "NdotH", "NdotV", "VdotH", "VdotL"].iter().map(|n| (n.to_string(), n.to_string(), F1)))
        .collect();
    let mut items = vec![
        ("GslVsIn".to_string(), struct_text("GslVsIn", &vs_in_fields)),
        ("GslVsOut".to_string(), struct_text("GslVsOut", &vs_out_fields)),
        ("GslFsIn".to_string(), "struct GslFsIn {\n    vs: GslVsOut,\n};\n".to_string()),
        ("GslGlobals".to_string(), struct_text("GslGlobals", &globals_fields)),
        ("GslObjectVs".to_string(), struct_text("GslObjectVs", &object_vs)),
        ("GslObjectFs".to_string(), struct_text("GslObjectFs", &object_fs)),
    ];
    host.structs.insert("GslVsIn".into(), vs_in_fields);
    host.structs.insert("GslVsOut".into(), vs_out_fields);
    host.structs.insert("GslFsIn".into(), vec![("vs".into(), "vs".into(), Ty::Struct("GslVsOut".into()))]);
    host.structs.insert("GslGlobals".into(), globals_fields);
    host.structs.insert("GslObjectVs".into(), object_vs.clone());
    host.structs.insert("GslObjectFs".into(), object_fs.clone());
    host.structs.insert("GslAngles".into(), angles);
    let (parameters, object_fns) = param_slots(xml, r, &object, &host, &[("gsl_object_vs", "GslObjectVs", &object_vs), ("gsl_object_fs", "GslObjectFs", &object_fs)])?;
    for (name, text) in object_fns {
        items.push((name, text));
    }

    // Pixel-Shader-Quelltext für die Interpolator-Analyse
    let fs_text: String = SUPPORTED
        .iter()
        .filter(|p| p.ends_with("_FS") || **p == "LIB_FUNCTION")
        .map(|p| blocks[p].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let packing = pack_outputs(&out_custom, &fs_text)?;

    let mut em = Emitter::new(&mut host);
    // Bibliotheken: gemeinsam, Vertex, Pixel
    for (pos, vertex) in [("LIB_FUNCTION", None), ("LIB_FUNCTION_VS", Some(true)), ("LIB_FUNCTION_FS", Some(false))] {
        let t = lex(&blocks[pos]).map_err(|e| format!("{pos}: {e}"))?;
        for (name, f) in syntax::library(&t) {
            em.add_function(&name, f, vertex);
        }
    }
    // Stufenfunktionen des Basisshaders als GSL: Injektion als Rumpf, danach das Standardverhalten.
    let stage = |em: &mut Emitter, head: &str, pos: &str, default: &str, vertex: bool| -> Result<(), String> {
        let src = format!("{head} {{\n{}\n{}\n}}", blocks.get(pos).map_or("", |s| s.as_str()), default);
        let t = lex(&src).map_err(|e| format!("{pos}: {e}"))?;
        let f = Parser::new(&t).function().map_err(|e| format!("{pos}: {e}"))?.ok_or("Stufenfunktion")?;
        em.add_function(&f.name.clone(), Ok(f), Some(vertex));
        Ok(())
    };
    let vs_args = "(VS_INPUT In, PerInstanceParameters instance, ObjectParameters object)";
    let fs_args = "(FS_INPUT In, FS_GLOBALS globals, PerInstanceParameters instance, ObjectParameters object)";
    stage(&mut em, &format!("float3 getPosition{vs_args}"), "GET_POSITION_VS", "return In.position.xyz;", true)?;
    stage(&mut em, &format!("float3 getNormal{vs_args}"), "GET_NORMAL_VS", "return In.normal.xyz;", true)?;
    stage(&mut em, &format!("float3 getTangent{vs_args}"), "GET_TANGENT_VS", "return In.tangent.xyz;", true)?;
    stage(
        &mut em,
        &format!("float3 getBitangent{vs_args}"),
        "GET_BITANGENT_VS",
        "return cross(getNormal(In, instance, object), getTangent(In, instance, object)) * getBitangentSide(In, object);",
        true,
    )?;
    stage(
        &mut em,
        &format!("float3 getUnnormalizedTangentSpaceNormal{fs_args}"),
        "GET_UNNORMALIZED_TANGENT_SPACE_NORMAL_FS",
        "return tex2DSample(normalMap, standardMaterialSampler, In.vs.defaultTexCoords).xyz - 0.5;",
        false,
    )?;
    stage(
        &mut em,
        &format!("float3 getTangentSpaceNormal{fs_args}"),
        "GET_TANGENT_SPACE_NORMAL_FS",
        "return normalize(getUnnormalizedTangentSpaceNormal(In, globals, instance, object));",
        false,
    )?;

    let parse_block = |pos: &str| -> Result<Vec<syntax::Stmt>, String> {
        let t = lex(&blocks[pos]).map_err(|e| format!("{pos}: {e}"))?;
        Parser::new(&t).statements().map_err(|e| format!("{pos}: {e}"))
    };
    let inject = |em: &mut Emitter, scope: &mut Scope, pos: &str, ret: &Ty| -> Result<String, String> {
        let stmts = parse_block(pos)?;
        if stmts.is_empty() {
            return Ok(String::new());
        }
        let body = em.block_body(scope, &stmts, ret, 2).map_err(|e| format!("{pos}: {e}"))?;
        Ok(format!("    // {pos}\n    {{\n{body}    }}\n"))
    };
    let call = |em: &mut Emitter, scope: &mut Scope, src: &str| -> Result<E, String> {
        let t = lex(src)?;
        let e = Parser::new(&t).expr()?;
        em.expr(scope, &e)
    };

    // ---------------------------------------------------------------- Vertex-Shader
    em.vertex = true;
    em.host.set_stage(true);
    let mut vs = Scope::new();
    vs.define("In", "l_In", Ty::Struct("GslVsIn".into()));
    vs.define("Out", "l_Out", Ty::Struct("GslVsOut".into()));
    vs.define("object", "l_object", Ty::Struct("GslObjectVs".into()));
    vs.define("instance", "l_instance", Ty::Struct("Instance".into()));
    let fill = inject(&mut em, &mut vs, "FILL_VERTEX_INPUT_VS", &Ty::Void)?;
    let position = call(&mut em, &mut vs, "getPosition(In, instance, object)").map_err(|e| format!("Position: {e}"))?;
    let normal = call(&mut em, &mut vs, "getNormal(In, instance, object)").map_err(|e| format!("Normale: {e}"))?;
    let tangent = call(&mut em, &mut vs, "getTangent(In, instance, object)").map_err(|e| format!("Tangente: {e}"))?;
    let side = if blocks["GET_BITANGENT_VS"].trim().is_empty() {
        "l_In.tangent.w".to_string()
    } else {
        let b = call(&mut em, &mut vs, "getBitangent(In, instance, object)").map_err(|e| format!("Bitangente: {e}"))?;
        format!("select(-1.0, 1.0, dot(cross(v_normal, v_tangent), {}) >= 0.0)", b.s)
    };
    let set_tex = inject(&mut em, &mut vs, "POST_SET_TEXCOORDS_VS", &Ty::Void)?;
    let vs_end = inject(&mut em, &mut vs, "VS_END", &Ty::Void)?;
    let vs_fn = format!(
        "fn gsl_vs(inp: MeshIn, inst: Instance, out: ptr<function, MeshOut>) -> GslVsResult {{
    gsl_mat = inst.params.x;
    var l_object = gsl_object_vs(materials[inst.params.x]);
    var l_instance = inst;
    var l_In: GslVsIn;
    l_In.position = inp.position;
    l_In.normal = inp.normal;
    l_In.tangent = vec4f(inp.tangent.xyz, -inp.tangent.w);
    l_In.texCoords0 = gsl_flip(inp.uv);
    l_In.texCoords1 = gsl_flip(inp.uv1);
    l_In.texCoords2 = gsl_flip(inp.uv23.xy);
    l_In.texCoords3 = gsl_flip(inp.uv23.zw);
    l_In.color = inp.paint;
    l_In.generic = inp.generic;
{fill}    let v_position = {};
    let v_normal = {};
    let v_tangent = {};
    let v_side = {side};
    var l_Out: GslVsOut;
    l_Out.defaultTexCoords = l_In.texCoords0;
    l_Out.vertexColor = l_In.color;
{set_tex}{vs_end}{}    var r: GslVsResult;
    r.pos = v_position;
    r.normal = v_normal;
    r.tangent = vec4f(v_tangent, -v_side);
    r.uv = gsl_flip(l_Out.defaultTexCoords);
    r.color = l_Out.vertexColor;
    return r;
}}
",
        position.s, normal.s, tangent.s, packing.pack
    );

    // ---------------------------------------------------------------- Pixel-Shader
    em.vertex = false;
    em.host.set_stage(false);
    let engine_vars: [(&str, Ty); 13] = [
        ("diffuseColor", F3),
        ("alpha", F1),
        ("roughness", F1),
        ("bakedAO", F1),
        ("metalness", F1),
        ("fresnelStrength", F1),
        ("clearCoat", F1),
        ("clearCoatRoughness", F1),
        ("clearCoatNormal", F3),
        ("emissiveColor", F3),
        ("reflectingLightingScale", F1),
        ("translucentLightingScale", F1),
        ("normal", F3),
    ];
    let fs_scope = || {
        let mut s = Scope::new();
        s.define("In", "l_In", Ty::Struct("GslFsIn".into()));
        s.define("globals", "l_globals", Ty::Struct("GslGlobals".into()));
        s.define("object", "l_object", Ty::Struct("GslObjectFs".into()));
        s.define("instance", "l_instance", Ty::Struct("Instance".into()));
        for (n, t) in &engine_vars {
            s.define(n, format!("l_{n}"), t.clone());
        }
        s
    };
    let mut fs = fs_scope();
    let start = inject(&mut em, &mut fs, "START_FS", &Ty::Void)?;
    let tsn = if normal_map {
        let e = call(&mut em, &mut fs, "getTangentSpaceNormal(In, globals, instance, object)").map_err(|e| format!("Normale: {e}"))?;
        format!(
            "    if cam.material_options.z > 0.5 {{
        let ts = {};
        let tb = cross(l_In.vs.worldNormal, l_In.vs.worldTangent.xyz) * l_In.vs.worldTangent.w;
        l_normal = normalize(l_In.vs.worldTangent.xyz * ts.x + tb * ts.y + l_In.vs.worldNormal * ts.z);
    }}
",
            e.s
        )
    } else {
        String::new()
    };
    let post_diffuse = inject(&mut em, &mut fs, "POST_DIFFUSE_COLOR_FS", &Ty::Void)?;
    let post_gloss = inject(&mut em, &mut fs, "POST_GLOSS_COLOR_FS", &Ty::Void)?;
    let post_material = inject(&mut em, &mut fs, "POST_MATERIAL_PROPERTIES_FS", &Ty::Void)?;
    let post_coat = inject(&mut em, &mut fs, "POST_CLEAR_COAT_FS", &Ty::Void)?;
    let alpha_fs = inject(&mut em, &mut fs, "ALPHA_FS", &Ty::Void)?;
    let emissive_fs = inject(&mut em, &mut fs, "EMISSIVE_FS", &Ty::Void)?;
    // Lichtfunktion mit den Einfügepunkten je Lichtquelle
    let mut ls = Scope::new();
    ls.define("object", "l_object", Ty::Struct("GslObjectFs".into()));
    ls.define("globals", "l_globals", Ty::Struct("GslGlobals".into()));
    for (n, t) in [("normal", F3), ("lightDir", F3), ("atten", F1), ("diffuseIrradiance", F1), ("specularShading", F3), ("diffuseColor", F3)] {
        ls.define(n, format!("l_{n}"), t);
    }
    ls.define("shadingAngles", "l_shadingAngles", Ty::Struct("GslAngles".into()));
    let post_angles = inject(&mut em, &mut ls, "GET_LIGHTING_POST_SHADING_ANGLES_FS", &Ty::Void)?;
    let post_spec = inject(&mut em, &mut ls, "POST_GET_SPECULAR_SHADING_FS", &Ty::Void)?;
    let hooks = !post_angles.is_empty() || !post_spec.is_empty();
    let light_fn = format!(
        "fn gsl_light(l_object: GslObjectFs, l_globals: GslGlobals, s: GslSurf, l: vec3f, atten: f32, flags: vec2f) -> vec3f {{
    var l_normal = s.n;
    var l_lightDir = l;
    var l_atten = atten;
    var l_shadingAngles = gsl_angles(s.n, s.v, l);
    var l_diffuseIrradiance = atten * l_shadingAngles.NdotL;
{post_angles}    var l_specularShading = gsl_specular(s, l_shadingAngles);
    var l_diffuseColor = s.diffuse;
{post_spec}    let coat = gsl_coat(s, l);
    let base = s.diffuse * (vec3f(1.0) - s.spec) * (l_diffuseIrradiance * s.diff_scale * flags.x)
        + l_specularShading * (atten * l_shadingAngles.NdotL * s.spec_scale * flags.y);
    return base * coat.x + vec3f(coat.y * atten * flags.y);
}}
"
    );
    let albedo = if albedo_map { "gsl_sample(0u, l_In.vs.defaultTexCoords)" } else { "mat.color" };
    let gloss = if gloss_map {
        "let g = gsl_sample(2u, l_In.vs.defaultTexCoords);
    var l_roughness = 1.0 - g.x;
    var l_bakedAO = g.y;
    var l_metalness = g.z;"
    } else {
        "var l_roughness = saturate(1.0 - mat.pbr.x);
    var l_bakedAO = mat.pbr.z;
    var l_metalness = mat.pbr.y;"
    };
    let emissive = if emissive_map { "gsl_sample(3u, l_In.vs.defaultTexCoords).rgb" } else { "vec3f(0.0)" };
    if !blocks["FINAL_POS_FS"].trim().is_empty() {
        return Err("FINAL_POS_FS mit aktivem Code nicht unterstützt".into());
    }
    // Lichtquellen mit den Einfügepunkten des Programms; ohne Einfügepunkte beleuchtet gsl_finish gemeinsam.
    let lit = if hooks {
        "    let s = gsl_surface(in, front, r);
    r.lit = gsl_light(l_object, l_globals, s, normalize(cam.sun_dir.xyz), gsl_sun_shadow(in, front), vec2f(1.0)) * cam.sun_color.rgb * cam.sun_dir.w;
    let count = local_light_count();
    for (var i = 0u; i < count; i = i + 1u) {
        let a = local_light(i, in.world_pos);
        if a.w <= 0.0 {
            continue;
        }
        let li = local_lights.lights[i];
        r.lit += gsl_light(l_object, l_globals, s, a.xyz, a.w, li.flags.xy) * li.color_drop.rgb;
    }
    r.custom_lit = true;
"
    } else {
        ""
    };
    let fs_fn = format!(
        "fn gsl_fs(in: MeshOut, front: bool, mode: u32) -> GslResult {{
    gsl_mat = in.material;
    let mat = materials[in.material];
    let tex_on = cam.material_options.y > 0.5;
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    var l_object = gsl_object_fs(mat);
    var l_instance: Instance;
    var l_In: GslFsIn;
    let n0 = normalize(in.normal);
    l_In.vs.defaultTexCoords = gsl_flip(in.uv);
    l_In.vs.worldNormal = n0;
    l_In.vs.worldTangent = vec4f(normalize(in.tangent.xyz + vec3f(1e-9)), -in.tangent.w);
    l_In.vs.worldPosition = in.world_pos;
    l_In.vs.vertexColor = in.vertex_color;
{}    var l_globals: GslGlobals;
    var l_normal = n0;
    let base_sample = {albedo};
    var l_diffuseColor = base_sample.rgb;
    var l_alpha = base_sample.a;
    {gloss}
    var l_fresnelStrength = 1.0;
    var l_clearCoat = 0.0;
    var l_clearCoatRoughness = 1.0;
    var l_clearCoatNormal = n0;
    var l_emissiveColor = {emissive};
    var l_reflectingLightingScale = 1.0;
    var l_translucentLightingScale = 1.0;
{start}{tsn}    if !front && mat.params.w > 0.5 {{
        l_normal = -l_normal;
    }}
{post_diffuse}{post_gloss}    l_fresnelStrength = mix(1.0, 0.3, l_roughness * l_roughness * (1.0 - l_metalness));
{post_material}    l_clearCoatNormal = l_normal;
{post_coat}{alpha_fs}{emissive_fs}    var r: GslResult;
    r.diffuse = l_diffuseColor;
    r.alpha = l_alpha;
    r.normal = l_normal;
    r.roughness = l_roughness;
    r.metalness = l_metalness;
    r.ao = l_bakedAO;
    r.fresnel = l_fresnelStrength;
    r.coat = l_clearCoat;
    r.coat_rough = l_clearCoatRoughness;
    r.coat_n = l_clearCoatNormal;
    r.emissive = l_emissiveColor;
    r.diff_scale = l_translucentLightingScale;
    r.spec_scale = l_reflectingLightingScale;
{lit}    return r;
}}
",
        packing.unpack
    );
    // Ausschnitt im Schattenpass: Alpha wie im Pixel-Shader (ohne Beleuchtung).
    let shadow_fn = if cutout && !blended {
        let mut sa = fs_scope();
        let need_start = blocks["ALPHA_FS"].contains("globals");
        let start = if need_start { inject(&mut em, &mut sa, "START_FS", &Ty::Void)? } else { String::new() };
        let alpha_fs = inject(&mut em, &mut sa, "ALPHA_FS", &Ty::Void)?;
        Some(format!(
            "fn gsl_shadow_alpha(in: MeshOut) -> f32 {{
    gsl_mat = in.material;
    let mat = materials[in.material];
    var l_object = gsl_object_fs(mat);
    var l_instance: Instance;
    var l_In: GslFsIn;
    let n0 = normalize(in.normal);
    l_In.vs.defaultTexCoords = gsl_flip(in.uv);
    l_In.vs.worldNormal = n0;
    l_In.vs.worldTangent = vec4f(normalize(in.tangent.xyz + vec3f(1e-9)), -in.tangent.w);
    l_In.vs.worldPosition = in.world_pos;
    l_In.vs.vertexColor = in.vertex_color;
{}    var l_globals: GslGlobals;
    var l_normal = n0;
    let base_sample = {albedo};
    var l_diffuseColor = base_sample.rgb;
    var l_alpha = base_sample.a;
    var l_roughness = 1.0;
    var l_bakedAO = 1.0;
    var l_metalness = 0.0;
    var l_fresnelStrength = 1.0;
    var l_clearCoat = 0.0;
    var l_clearCoatRoughness = 1.0;
    var l_clearCoatNormal = n0;
    var l_emissiveColor = vec3f(0.0);
    var l_reflectingLightingScale = 1.0;
    var l_translucentLightingScale = 1.0;
{start}{alpha_fs}    return l_alpha;
}}
",
            packing.unpack
        ))
    } else {
        None
    };
    items.extend(em.items.drain(..));
    if hooks {
        items.push(("gsl_light".into(), light_fn));
    }
    items.push(("gsl_vs".into(), vs_fn));
    items.push(("gsl_fs".into(), fs_fn));
    let shadow = shadow_fn.is_some();
    if let Some(s) = shadow_fn {
        items.push(("gsl_shadow_alpha".into(), s));
    }
    drop(em);
    let maps = host.maps.clone();
    let generic = Generic { items, shadow, blended };
    let program = Arc::new(crate::gsl::Program::generic(generic, parameters, maps, cutout));
    crate::gsl::validate_programs(std::slice::from_ref(&program))?;
    Ok(program)
}

// ---------------------------------------------------------------------------------------------------------
// Zusammenbau im Mesh-Shader

/// WGSL aller allgemeinen Programme: gemeinsame Bausteine nur einmal (gleicher Text nach Umbenennung).
/// Ergebnis: (Quelltext, Vertex-Verteiler, Pixel-Verteiler deckend, Pixel-Verteiler Blending, Schatten-Verteiler).
pub(crate) fn assemble(programs: &[(usize, &Generic)], bindless: bool) -> (String, String, String, String, String) {
    let mut out = String::from(include_str!("../shaders/gsl_host.wgsl"));
    out += if bindless { TEX_BINDLESS } else { TEX_NONE };
    let mut seen: HashMap<String, String> = HashMap::new();
    // Gleiche Stufenfunktionen teilen sich einen Zweig.
    let mut cases: [Vec<(String, Vec<String>)>; 4] = Default::default();
    for (idx, g) in programs {
        let mut names: HashMap<String, String> = HashMap::new();
        for (local, text) in &g.items {
            let mut canon_map = names.clone();
            canon_map.insert(local.clone(), "@SELF".into());
            let canon = rename(text, &canon_map);
            let global = match seen.get(&canon) {
                Some(g) => g.clone(),
                None => {
                    let g = format!("{local}_g{}", seen.len());
                    let mut m = names.clone();
                    m.insert(local.clone(), g.clone());
                    out += &rename(text, &m);
                    seen.insert(canon, g.clone());
                    g
                }
            };
            names.insert(local.clone(), global);
        }
        let id = format!("{}u", idx + 1);
        for (k, name) in ["gsl_vs", "gsl_fs", "gsl_shadow_alpha", "gsl_fs"].iter().enumerate() {
            // Pixel-Shader nur in den Pässen des Materials: deckend/Ausschnitt (1) bzw. Blending (3).
            if (k == 1 && g.blended) || (k == 3 && !g.blended) {
                continue;
            }
            if let Some(f) = names.get(*name) {
                match cases[k].iter_mut().find(|c| &c.0 == f) {
                    Some(c) => c.1.push(id.clone()),
                    None => cases[k].push((f.clone(), vec![id.clone()])),
                }
            }
        }
    }
    // Verteiler als if-Kette statt switch: FXC (DX12) bricht bei switch-Zweigen mit diesen Aufrufen intern ab
    // („no storage type for block output“).
    let vertex = dispatch("mat.gsl.x", &cases[0], |f| format!(
        "let r = {f}(in, inst, &out);
        pos = r.pos;
        norm = r.normal;
        tangent = r.tangent.xyz;
        tangent_w = r.tangent.w;
        uv = r.uv;
        vertex_color = r.color;"
    ));
    // discard nur im Einstiegspunkt: FXC lehnt discard in Funktionen mit Rückgabewert ab (X3507).
    let fragment = dispatch("materials[in.material].gsl.x", &cases[1], |f| format!(
        "let r = {f}(in, front, mode); if mode == 1u && r.alpha < materials[in.material].params.x {{ discard; }} return gsl_finish(in, front, mode, r);"
    ));
    let blend = dispatch("materials[in.material].gsl.x", &cases[3], |f| format!("return gsl_finish(in, front, mode, {f}(in, front, mode));"));
    let shadow = dispatch("mat.gsl.x", &cases[2], |f| format!("if {f}(in) < mat.params.x {{ discard; }} return;"));
    (out, vertex, fragment, blend, shadow)
}

/// `{ let gsl_sel = <selector>; if gsl_sel == 1u || … { <body> } else if … }` für die Programmzweige.
fn dispatch(selector: &str, cases: &[(String, Vec<String>)], body: impl Fn(&str) -> String) -> String {
    if cases.is_empty() {
        return String::new();
    }
    let mut out = format!("{{\n    let gsl_sel = {selector};\n    ");
    for (i, (f, ids)) in cases.iter().enumerate() {
        let cond: Vec<String> = ids.iter().map(|id| format!("gsl_sel == {id}")).collect();
        out += &format!("{}if {} {{\n        {}\n    }}", if i > 0 { " else " } else { "" }, cond.join(" || "), body(f));
    }
    out + "\n}\n"
}

/// Ganze Bezeichner ersetzen.
fn rename(text: &str, map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &text[s..i];
            out += map.get(w).map_or(w, |x| x.as_str());
        } else if c.is_ascii_digit() {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
            out += &text[s..i];
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

const TEX_BINDLESS: &str = r#"
fn gsl_sample(k: u32, uv: vec2f) -> vec4f {
    let u = gsl_flip(uv);
    let dx = dpdx(u);
    let dy = dpdy(u);
    let id = gsl_tex_id(k);
    if id == 0u || gsl_engine_off(k) {
        return gsl_neutral(k);
    }
    return textureSampleGrad(textures[id], tex_sampler, u, dx, dy);
}

fn gsl_sample_level(k: u32, uv: vec2f, lod: f32) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u || gsl_engine_off(k) {
        return gsl_neutral(k);
    }
    return textureSampleLevel(textures[id], tex_sampler, gsl_flip(uv), lod);
}

// 2D-Arrays: Better GE lädt die ersten beiden Ebenen übereinander (assets::dds::animation_planes).
fn gsl_sample_array_level(k: u32, uv: vec2f, layer: f32, lod: f32) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec4f(0.0);
    }
    let v = (clamp(round(layer), 0.0, 1.0) + fract(1.0 - uv.y)) * 0.5;
    return textureSampleLevel(textures[id], tex_sampler, vec2f(uv.x, v), lod);
}

fn gsl_fetch(k: u32, p: vec2i) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec4f(0.0);
    }
    let size = vec2i(textureDimensions(textures[id], 0));
    return textureLoad(textures[id], vec2i(clamp(p.x, 0, size.x - 1), size.y - 1 - clamp(p.y, 0, size.y - 1)), 0);
}

fn gsl_fetch_array(k: u32, p: vec2i, layer: i32) -> vec4f {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec4f(0.0);
    }
    let size = vec2i(textureDimensions(textures[id], 0));
    let h = max(size.y / 2, 1);
    let y = clamp(layer, 0, 1) * h + (h - 1 - clamp(p.y, 0, h - 1));
    return textureLoad(textures[id], vec2i(clamp(p.x, 0, size.x - 1), y), 0);
}

fn gsl_tex_size(k: u32, array: bool) -> vec2u {
    let id = gsl_tex_id(k);
    if id == 0u {
        return vec2u(1u);
    }
    let s = textureDimensions(textures[id], 0);
    return select(s, vec2u(s.x, max(s.y / 2u, 1u)), array);
}
"#;

const TEX_NONE: &str = r#"
fn gsl_sample(k: u32, uv: vec2f) -> vec4f {
    return gsl_neutral(k);
}

fn gsl_sample_level(k: u32, uv: vec2f, lod: f32) -> vec4f {
    return gsl_neutral(k);
}

fn gsl_sample_array_level(k: u32, uv: vec2f, layer: f32, lod: f32) -> vec4f {
    return vec4f(0.0);
}

fn gsl_fetch(k: u32, p: vec2i) -> vec4f {
    return vec4f(0.0);
}

fn gsl_fetch_array(k: u32, p: vec2i, layer: i32) -> vec4f {
    return vec4f(0.0);
}

fn gsl_tex_size(k: u32, array: bool) -> vec2u {
    return vec2u(1u);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use assets::shader_xml::{resolve, MaterialShaderInput};
    use std::path::{Path, PathBuf};

    pub(crate) fn basegame() -> Option<PathBuf> {
        let p = PathBuf::from(std::env::var("FS25_DIR").unwrap_or_else(|_| "C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25".into()));
        p.join("data/shaders/vehicleShader.xml").exists().then_some(p)
    }

    pub(crate) fn reader(base: &Path, shader: &Path) -> impl Fn(&str) -> Result<String, String> {
        let base = base.to_path_buf();
        let dir = shader.parent().unwrap().to_path_buf();
        move |name: &str| {
            let path = match name.strip_prefix("$data/") {
                Some(rest) => base.join("data").join(rest),
                None => dir.join(name),
            };
            std::fs::read(&path).map(|b| shader_xml::decode_text(&b)).map_err(|e| format!("{}: {e}", path.display()))
        }
    }

    const MINI: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<CustomShader version="5">
    <Parameters>
        <Parameter name="tint" target="tint" type="float3" group="base" defaultValue="1 0.5 0.25"/>
        <Parameter name="ids" target="ids" type="float4" group="base" arraySize="2" defaultValue="0 0 0 0"/>
    </Parameters>
    <Textures>
        <Texture name="detail" group="base" defaultColorProfile="sRGB" defaultFilename="detail.png"/>
        <Texture name="extra" group="base" defaultColorProfile="sRGB"/>
    </Textures>
    <LodLevel startDistance="0">
        <CodeInjections>
            <CodeInjection position="OBJECT_PARAMETERS"><![CDATA[ float3 tint; float4 ids[2]; ]]></CodeInjection>
            <CodeInjection position="FS_GLOBALS"><![CDATA[ float3 gColor; ]]></CodeInjection>
            <CodeInjection position="VS_OUTPUT"><![CDATA[ float3 localPosition : TEXCOORDn; int index : TEXCOORDn; ]]></CodeInjection>
            <CodeInjection position="LIB_FUNCTION"><![CDATA[
#include "lib.gsl"
]]></CodeInjection>
            <CodeInjection position="POST_SET_TEXCOORDS_VS"><![CDATA[
    Out.localPosition = In.position.xyz;
    Out.index = int(clamp(floor(In.texCoords1.x), 0, 7));
]]></CodeInjection>
            <CodeInjection position="START_FS"><![CDATA[
    globals.gColor = scale(tex2DSample(detail, standardMaterialSampler, In.vs.localPosition.xz).rgb) * object.tint;
    globals.gColor.yz *= object.ids[In.vs.index / 4][In.vs.index % 4] > 0 ? 2 : 1;
    globals.gColor += tex2DSample(extra, standardMaterialSampler, In.vs.defaultTexCoords).rgb;
]]></CodeInjection>
            <CodeInjection position="POST_DIFFUSE_COLOR_FS"><![CDATA[ diffuseColor = globals.gColor; ]]></CodeInjection>
        </CodeInjections>
    </LodLevel>
</CustomShader>
"#;

    fn mini(xml: &str, lib: &'static str) -> Result<Arc<crate::gsl::Program>, String> {
        let xml = ShaderXml::parse(xml).map_err(|e| e.to_string())?;
        let r = resolve(&xml, &MaterialShaderInput::default());
        let read = move |name: &str| if name == "lib.gsl" { Ok(lib.to_string()) } else { Err(format!("{name} fehlt")) };
        compile(&xml, &r, MaterialInput::default(), &read)
    }

    /// Änderungen an XML und Include ergeben ein neues Programm; nicht unterstützte Syntax wird gemeldet.
    #[test]
    fn xml_changes_take_effect_and_errors_are_reported() {
        let lib = "float3 scale(float3 c) { return c * 0.5; }";
        let a = mini(MINI, lib).unwrap();
        assert_eq!(a.parameters, ["tint", "ids[0]", "ids[1]"]);
        assert_eq!(a.maps, ["detail"], "Textur ohne Datei ist ungebunden (0) und belegt keinen Slot");
        let text = |p: &crate::gsl::Program| p.generic.as_ref().unwrap().items.iter().map(|i| i.1.clone()).collect::<String>();
        assert!(text(&a).contains("vec4f(0.0)"), "ungebundene Textur liefert 0");
        assert!(text(&a).contains("bitcast<i32>(in.sections.x)"), "int-Interpolator flach");
        let b = mini(MINI, "float3 scale(float3 c) { return c * 0.25; }").unwrap();
        assert_ne!(text(&a), text(&b), "Include geändert");
        let c = mini(&MINI.replace("* object.tint", "+ object.tint"), lib).unwrap();
        assert_ne!(text(&a), text(&c), "XML geändert");
        let e = mini(&MINI.replace("* object.tint", "* unknownFunction(object.tint)"), lib).unwrap_err();
        assert!(e.contains("unknownFunction"), "{e}");
        let e = mini(&MINI.replace("POST_DIFFUSE_COLOR_FS", "NEW_ENGINE_POSITION_FS"), lib).unwrap_err();
        assert!(e.contains("NEW_ENGINE_POSITION_FS"), "{e}");
        crate::gsl::validate_programs(&[a, b, c]).unwrap();
    }

    /// Alle Varianten des installierten vehicleShader übersetzen und gemeinsam validieren.
    #[test]
    #[ignore = "benötigt das Basegame"]
    fn vehicle_shader_all_variations() {
        let Some(base) = basegame() else { return };
        let path = base.join("data/shaders/vehicleShader.xml");
        let xml = ShaderXml::load(&path).unwrap();
        let read = reader(&base, &path);
        let mut names: Vec<Option<&str>> = vec![None];
        names.extend(xml.variations.iter().map(|v| Some(v.name.as_str())));
        let mut programs = Vec::new();
        let mut errors = Vec::new();
        for v in &names {
            for alpha in [false, true] {
                for maps in [MaterialInput { albedo: true, normal: true, gloss: true, emissive: false }, MaterialInput::default()] {
                    let custom = [("trackArray".to_string(), 1), ("lightsIntensity".to_string(), 2)];
                    let r = resolve(&xml, &MaterialShaderInput { variation: *v, parameters: &[], custom_maps: &custom, alpha_blending: alpha });
                    match compile(&xml, &r, maps, &read) {
                        Ok(p) => programs.push(p),
                        Err(e) => errors.push(format!("{} alpha={alpha} {:?}: {e}", v.unwrap_or("base"), maps)),
                    }
                }
            }
        }
        assert!(errors.is_empty(), "{} Fehler:\n{}", errors.len(), errors.join("\n\n"));
        assert_eq!(programs.len(), names.len() * 4);
        let t = std::time::Instant::now();
        let source = crate::gsl::mesh_source(true, &programs, false);
        crate::gsl::validate_programs(&programs).unwrap();
        eprintln!("{} Programme: {} KB WGSL, Validierung {:.1} s", programs.len(), source.len() / 1024, t.elapsed().as_secs_f32());
    }

    /// Abdeckung über alle Shader-XMLs des Basegames (bzw. `SHADER_DIR`): je Shader übersetzte Varianten und die
    /// Gründe der Fehlschläge. Bericht statt Prüfung; misst den Fortschritt der allgemeinen Übersetzung.
    #[test]
    #[ignore = "benötigt das Basegame"]
    fn coverage_report() {
        let Some(base) = basegame() else { return };
        let dir = std::env::var("SHADER_DIR").map_or_else(|_| base.join("data/shaders"), PathBuf::from);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        files.retain(|p| p.extension().is_some_and(|e| e == "xml"));
        files.sort();
        let (mut full, mut ok_all, mut count_all) = (0, 0, 0);
        let mut reasons: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = Default::default();
        for path in &files {
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let xml = match ShaderXml::load(path) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("{name}: XML {e}");
                    continue;
                }
            };
            let read = reader(&base, path);
            // Alle Custom-Maps gelten als belegt, sonst verdeckt „ohne Datei“ die Lücken des Übersetzers.
            let custom: Vec<(String, u32)> = xml.textures.iter().enumerate().map(|(i, t)| (t.name.clone(), i as u32 + 1)).collect();
            let mut names: Vec<Option<&str>> = vec![None];
            names.extend(xml.variations.iter().map(|v| Some(v.name.as_str())));
            let (mut ok, mut count) = (0, 0);
            for v in &names {
                for alpha in [false, true] {
                    let r = resolve(&xml, &MaterialShaderInput { variation: *v, parameters: &[], custom_maps: &custom, alpha_blending: alpha });
                    let maps = MaterialInput { albedo: true, normal: true, gloss: true, emissive: false };
                    count += 1;
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile(&xml, &r, maps, &read)));
                    match r.unwrap_or_else(|_| Err("Absturz des Übersetzers".into())) {
                        Ok(_) => ok += 1,
                        Err(e) => {
                            let e: String = e.lines().next().unwrap_or("").chars().take(160).collect();
                            reasons.entry(e).or_default().insert(name.clone());
                        }
                    }
                }
            }
            full += (ok == count) as usize;
            ok_all += ok;
            count_all += count;
            eprintln!("{:5.1} %  {ok:3}/{count:3}  {name}", 100.0 * ok as f32 / count as f32);
        }
        let mut reasons: Vec<_> = reasons.into_iter().collect();
        reasons.sort_by_key(|r| std::cmp::Reverse(r.1.len()));
        for (reason, shaders) in &reasons {
            eprintln!("{:3}x {reason}  {:?}", shaders.len(), shaders.iter().take(6).collect::<Vec<_>>());
        }
        eprintln!("{full}/{} Shader vollständig, {ok_all}/{count_all} Konfigurationen", files.len());
    }
}
