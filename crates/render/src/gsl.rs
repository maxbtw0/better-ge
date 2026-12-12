//! Begrenzter GSL-Übersetzer für POST_DIFFUSE_COLOR_FS. Nur bekannte Operationen
//! erzeugen WGSL. Materialwerte und Textur-IDs bleiben Daten im Materialpuffer.
use assets::shader_xml::{self, ResolvedShader, ShaderXml};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    body: String,
    helpers: String,
    pub parameters: Vec<String>,
    pub maps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding<T> {
    pub program: Arc<Program>,
    pub params: [[f32; 4]; 4],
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
        return Err(format!("Kein freier Materialplatz für {name}"));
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
    Err("Block nicht geschlossen".into())
}

struct Compiler<'a> {
    xml: &'a ShaderXml,
    resolved: &'a ResolvedShader,
    program: Program,
    library: String,
}

impl Compiler<'_> {
    // Hilfsfunktionen aus den Includes nur übersetzen, wenn der aktive Zweig sie verwendet.
    fn helper(&mut self, name: &str) -> Result<(), String> {
        if self.program.helpers.contains(&format!("fn gsl_ID_{name}(")) {
            return Ok(());
        }
        let lib = self.library.clone();
        let all = tokens(&lib);
        for (i, w) in all.windows(3).enumerate() {
            let Some(ret) = ty(w[0]) else { continue };
            if w[1] != name || w[2] != "(" {
                continue;
            }
            let mut t = &all[i + 3..];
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
            return Ok(());
        }
        Err(format!("Fehlende GSL-Funktion {name}"))
    }

    fn translate(
        &mut self,
        mut t: &[&str],
        mut locals: Vec<(String, &'static str)>,
        helper: bool,
    ) -> Result<String, String> {
        let mut out = String::new();
        if t.len() > 2048 {
            return Err("GSL-Block zu groß".into());
        }
        while !t.is_empty() {
            let s = t[0];
            let mut n = 1;
            let word = match t {
                // Im trockenen Viewport ist dieser Zweig immer inaktiv.
                ["if", "(", "globals", ".", "gIsSnowing", ")", "{", ..] => {
                    t = &t[7 + block_end(&t[6..])?..];
                    continue;
                }
                ["object", ".", target, ..] if !helper => {
                    let p = self
                        .xml
                        .parameters
                        .iter()
                        .find(|p| p.target == *target || (p.target.is_empty() && p.name == *target))
                        .filter(|p| self.resolved.param(&p.name).is_some())
                        .ok_or_else(|| format!("Parameter {target}"))?;
                    let i = slot(&mut self.program.parameters, &p.name, 4)?;
                    let suffix = match p.kind.components() {
                        1 => ".x",
                        2 => ".xy",
                        3 => ".xyz",
                        4 => "",
                        _ => return Err(target.to_string()),
                    };
                    n = 3;
                    format!("mat.gsl_params[{i}]{suffix}")
                }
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
                        .ok_or_else(|| format!("Textur {name}"))?;
                    let i = slot(&mut self.program.maps, name, 3)? + 1;
                    n = 8;
                    format!("sample_tex(mat.gsl[{i}], in.uv, ddx, ddy)")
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
                [var, ".", sw @ ("xx" | "xxx" | "xxxx"), ..]
                    if locals.iter().any(|(v, kind)| v == var && *kind == "f32") => {
                    n = 3;
                    format!("vec{}f(v_{var})", sw.len())
                }
                _ if locals.iter().any(|(v, _)| v == s) => format!("v_{s}"),
                [name, "(", ..] if !helper => {
                    self.helper(name)?;
                    format!("gsl_ID_{name}")
                }
                _ => return Err(format!("Nicht unterstützt: {s}")),
            };
            out.push_str(&word);
            out.push(' ');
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

pub(crate) fn mesh_source(bindless: bool, programs: &[Arc<Program>]) -> String {
    let base = crate::shaders::mesh(bindless);
    if programs.is_empty() {
        return base;
    }
    let mut helpers = BUILTINS.to_string();
    let mut code = String::from(
        "if mat.gsl.x != 0u { let facing = abs(dot(n, normalize(cam.position.xyz - in.world_pos)));\n",
    );
    for (idx, p) in programs.iter().enumerate() {
        let id = (idx + 1).to_string();
        helpers += &p.helpers.replace("_ID_", &format!("_{id}_"));
        let guard = if p.maps.is_empty() { "" } else { " && tex_on" };
        code += &format!(
            "if mat.gsl.x == {id}u{guard} {{ {} }}\n",
            p.body.replace("_ID_", &format!("_{id}_"))
        );
    }
    code += "}";
    base.replace("// POST_DIFFUSE_COLOR_FS", &code) + &helpers
}

pub fn compile(
    xml: &ShaderXml,
    r: &ResolvedShader,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Arc<Program>, String> {
    if !r.variation_known {
        return Err("Unbekannte Variante".into());
    }
    let lod = xml.lod_levels.first().ok_or("LodLevel fehlt")?;
    let body = shader_xml::preprocess(
        lod.injection("POST_DIFFUSE_COLOR_FS")
            .ok_or("POST_DIFFUSE_COLOR_FS fehlt")?,
        &r.config_defines,
    )
    .1;
    let mut library = String::new();
    let lib = shader_xml::preprocess(
        lod.injection("LIB_FUNCTION").unwrap_or_default(),
        &r.config_defines,
    )
    .1;
    for line in lib.lines() {
        if let Some(path) = line.trim().strip_prefix("#include") {
            let path = path.trim().trim_matches('"');
            library += &shader_xml::strip_comments(&read(path)?);
        } else {
            library += line
        }
        library.push('\n');
    }
    let mut c = Compiler {
        xml,
        resolved: r,
        library,
        program: Program {
            body: String::new(),
            helpers: String::new(),
            parameters: vec![],
            maps: vec![],
        },
    };
    c.program.body = c.translate(&tokens(&body), vec![], false)?;
    let p = Arc::new(c.program);
    let source = mesh_source(true, std::slice::from_ref(&p));
    let module = naga::front::wgsl::parse_str(&source).map_err(|e| e.emit_to_string(&source))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(&source))?;
    Ok(p)
}
