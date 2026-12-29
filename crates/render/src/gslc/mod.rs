//! Allgemeine Übersetzung von GIANTS-Custom-Shadern (GSL) nach WGSL, siehe `docs/plans/shader-uebersetzer.md`.
//!
//! Der Übersetzer kennt keine Shader-Namen, nur die Sprache und die Engine-Umgebung:
//!
//! 1. [`pre`] setzt die CodeInjections der Shader-XML in den eigenen Basisshader (`shaders/base.gsl`) ein und wertet
//!    Includes, Defines und Makros aus.
//! 2. [`syntax`] zerlegt das Ergebnis, [`emit`] übersetzt die erreichbaren Funktionen typgeprüft nach WGSL.
//! 3. [`host`] und `shaders/gsl_host.wgsl` liefern Engine-Werte, Texturen und Beleuchtung.
//! 4. Dieses Modul baut die Ein- und Ausgänge der Stufen und fügt die Programme in den Mesh-Shader ein.
//!
//! Ändert sich die XML oder ein Include, ergibt das Neuladen ein neues Programm ohne neuen Build. Nicht unterstützte
//! Sprachmittel oder Engine-Funktionen melden den Grund; das Material nutzt dann die Standardvorschau. Fehlen nur
//! Zusätze wie Brechung, läuft das Programm ohne sie ([`crate::gsl::Program::omitted`]).
pub(crate) mod emit;
pub(crate) mod host;
mod intrinsics;
pub(crate) mod pre;
pub(crate) mod syntax;

use assets::shader_xml::{ResolvedShader, ShaderXml};
use emit::{Emitter, Sc, Ty};
use host::Engine;
use pre::{Pre, Stage};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use syntax::{lex, Field};

pub use host::MAX_MAPS;

/// Material-Texturen der i3d, aus denen die Engine Defines setzt (`ALBEDO_MAP`, `NORMAL_MAP`, …).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MaterialInput {
    pub albedo: bool,
    pub normal: bool,
    pub gloss: bool,
    pub emissive: bool,
    /// `<Refractionmap>`: `bumpScale` und `coeff` als Bitmuster. Fest im Programm, das Basegame nutzt nur wenige Werte.
    pub refraction: Option<[u32; 2]>,
}

/// Übersetztes Programm: WGSL-Bausteine mit programmlokalen Namen (siehe [`assemble`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Generic {
    pub(crate) items: Vec<(String, String)>,
    /// `gsl_shadow` vorhanden (Ausschnitt im Schattenpass).
    pub(crate) shadow: bool,
    /// `ALPHA_BLENDED`: nur im Blend-Pass, sonst nur in den deckenden Pässen.
    pub(crate) blended: bool,
}

/// Wann ein deckendes Material ausgeschnitten wird.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AlphaTest {
    /// Nie: Der Shader entfernt `ALPHA_TESTED`.
    Off,
    /// Wie ohne Custom-Shader: wenn die Diffuse Map ein benutztes Alpha hat.
    #[default]
    Auto,
    /// Der Shader verlangt es (`ALPHA_TESTED` bzw. `alphaForceMode="use"`).
    Always,
}

/// Größte Zahl an Parameter-Slots (vec4) je Material (`Material.gsl_params`). Nur gelesene Parameter belegen einen.
pub const MAX_PARAMS: usize = 48;

/// Stapelspeicher für Threads, die Shader prüfen oder kompilieren (rekursiver Abstieg in Naga und FXC).
pub(crate) const STACK: usize = 64 << 20;

const BASE: &str = include_str!("../shaders/base.gsl");

/// Einfügepunkte ohne sichtbare Wirkung im Editor (Bewegungsvektoren, Bildschirmraum-Spiegelungen der Engine,
/// Mip-Debug, Abtaststufen des Occlusion Mappings, LOD-Überblendung).
const SILENT: [&str; 11] = [
    "GET_PREV_POSITION_VS",
    "VS_SHADING_RATE",
    "CALC_SHOW_MIP_LEVELS_FS",
    "GET_ENV_MAP_COLOR_FS",
    "GET_MOTION_VECTOR_AND_BLEND_FACTOR_FS",
    "GET_DISTANCE_BLEND_INVERSE_ALPHA_FS",
    "SCREEN_SPACE_REFLECTIONS_CLEAR_COAT_THRESHOLD",
    "SCREEN_SPACE_REFLECTIONS_CLEAR_COAT_EXPORT",
    "SCREEN_SPACE_REFLECTIONS_BASE_LAYER_EXPORT",
    "SCREEN_SPACE_REFLECTIONS_EXPORT_PRE_MASKING",
    "SCREEN_SPACE_REFLECTIONS_EXPORT",
];

/// Verständlicher Name eines ausgelassenen Einfügepunkts.
fn describe(position: &str) -> String {
    let what = match position {
        "GET_FOG_COLOR_FS" => t!("Custom fog"),
        "GET_LIGHTING_FS" => t!("Custom lighting"),
        _ => return t!("Insertion point {position}"),
    };
    format!("{what} ({position})")
}

// ---------------------------------------------------------------------------------------------------------
// Quelltext

/// Ausgewerteter Quelltext eines Shaders in einer Variante.
struct Source<'a> {
    pre: Pre<'a>,
    /// Ausgelassene Einfügepunkte (lesbar).
    omitted: Vec<String>,
}

/// Material-Defines der Engine.
fn engine_defines(r: &ResolvedShader, m: MaterialInput, blended: bool) -> Vec<String> {
    let maps = [(m.albedo, "ALBEDO_MAP"), (m.normal, "NORMAL_MAP"), (m.gloss, "GLOSS_MAP"), (m.emissive, "EMISSIVE_MAP")];
    let mut d: Vec<String> = r.defines.clone();
    d.extend(maps.iter().filter(|x| x.0).map(|x| x.1.to_string()));
    // NOT_IN_ZFILL: kein Tiefen-Vorlauf, Ausschnitte gehören in den Hauptpass.
    d.extend(["SPECULAR", "LIGHTING", "DIFFUSE", "FOG_INSCATTERING", "NOT_IN_ZFILL"].map(String::from));
    if !blended {
        // Ob die Engine ausschneidet, entscheidet die Diffuse Map. Shader können das Define entfernen (glowShader).
        d.push("ALPHA_TESTED".into());
    } else if m.refraction.is_some() {
        d.push("REFRACTION_MAP".into());
    }
    d
}

fn run<'a>(
    defines: &[String],
    variation: Option<&str>,
    read: &'a dyn Fn(&str) -> Result<String, String>,
    inject: &'a dyn Fn(&str) -> String,
) -> Result<Pre<'a>, String> {
    let mut pre = Pre::new(read, inject);
    for d in defines {
        pre.define(d);
    }
    if let Some(code) = variation {
        pre.run(code)?;
    }
    pre.run(BASE)?;
    Ok(pre)
}

/// `globals.feld` links bzw. rechts von Zuweisungen.
fn globals_access(code: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    use syntax::Tok::{Ident, Punct};
    let t = lex(code).unwrap_or_default();
    let (mut writes, mut reads) = (BTreeSet::new(), BTreeSet::new());
    for (i, w) in t.windows(3).enumerate() {
        let (Ident(a), Punct("."), Ident(f)) = (&w[0], &w[1], &w[2]) else { continue };
        if a != "globals" {
            continue;
        }
        let next = if matches!(t.get(i + 3), Some(Punct("."))) { i + 5 } else { i + 3 };
        match t.get(next) {
            Some(Punct("=")) => writes.insert(f.clone()),
            Some(Punct("+=" | "-=" | "*=" | "/=")) => writes.insert(f.clone()) | reads.insert(f.clone()),
            _ => reads.insert(f.clone()),
        };
    }
    (writes, reads)
}

/// Einfügepunkte der XML, die der Basisshader nicht kennt: still auslassen, benennen oder ablehnen.
fn leftovers(xml: &ShaderXml, pre: &mut Pre) -> Result<Vec<String>, String> {
    let mut omitted = Vec::new();
    let used: String = pre.out.iter().map(|x| x.1.as_str()).collect();
    let (_, reads) = globals_access(&used);
    for c in &xml.lod_levels[0].code_injections {
        let p = c.position.as_str();
        if pre.asked.contains(p) || SILENT.contains(&p) {
            continue;
        }
        let at = pre.out.len();
        pre.out.push((Stage::Shared, String::new()));
        pre.run(&c.code).map_err(|e| format!("{p}: {e}"))?;
        let code: String = pre.out.drain(at..).map(|x| x.1).collect();
        if code.trim().is_empty() {
            continue;
        }
        // Geometrie ohne den Einfügepunkt wäre falsch, ein fehlender Zusatz im Pixel-Shader ist es nicht – außer
        // anderer Code verlässt sich auf seine Werte.
        if !p.ends_with("_FS") {
            return Err(t!("Insertion point {p} not supported"));
        }
        if let Some(g) = globals_access(&code).0.iter().find(|g| reads.contains(*g)) {
            return Err(t!("Insertion point {p} not supported (provides globals.{g})"));
        }
        omitted.push(describe(p));
    }
    Ok(omitted)
}

// ---------------------------------------------------------------------------------------------------------
// Ein- und Ausgänge der Stufen

/// Materialparameter in `gsl_params`: Slot-Name (`colorScale`, `lightIds[2]`) je vec4.
struct Slots<'a> {
    xml: &'a ShaderXml,
    resolved: &'a ResolvedShader,
    names: Vec<String>,
}

impl Slots<'_> {
    fn slot(&mut self, name: String) -> Result<usize, String> {
        if let Some(i) = self.names.iter().position(|n| *n == name) {
            return Ok(i);
        }
        if self.names.len() >= MAX_PARAMS {
            return Err(t!("More than {MAX_PARAMS} parameter slots"));
        }
        self.names.push(name);
        Ok(self.names.len() - 1)
    }

    /// WGSL-Zuweisungen `target = …` für ein Feld von `ObjectParameters` bzw. `PerInstanceParameters`. Felder ohne
    /// XML-Parameter füllt die Engine zur Laufzeit; sie bleiben 0.
    fn fill(&mut self, target: &str, f: &Field, ty: &Ty, instance: bool) -> Result<String, String> {
        let p = self.xml.parameters.iter().find(|p| p.target == f.name || (p.target.is_empty() && p.name == f.name));
        let Some(p) = p.filter(|p| self.resolved.param(&p.name).is_some()) else { return Ok(String::new()) };
        let value = |ty: &Ty, i: usize| -> Result<String, String> {
            let Ty::Num(sc, n) = ty else { return Err(t!("Parameter {} with type {}", f.name, f.ty)) };
            let mut v = format!("m.gsl_params[{i}]");
            if instance {
                if let Some(j) = crate::gsl::instance_slot(&p.name) {
                    v = format!("select({v}, inst.overrides[{j}], (inst.params.w & {}u) != 0u)", 1u32 << j);
                }
            }
            let v = format!("({v}).{}", &"xyzw"[..*n as usize]);
            let t = ty.wgsl();
            Ok(match sc {
                Sc::F => v,
                Sc::B => format!("({v} != {}(0.0))", Ty::Num(Sc::F, *n).wgsl()),
                _ => format!("{t}({v})"),
            })
        };
        Ok(match ty {
            Ty::Array(t, n) => {
                let mut s = String::new();
                for k in 0..*n {
                    let i = self.slot(format!("{}[{k}]", p.name))?;
                    s += &format!("    {target}.f_{}[{k}] = {};\n", f.name, value(t, i)?);
                }
                s
            }
            _ => {
                let i = self.slot(p.name.clone())?;
                format!("    {target}.f_{} = {};\n", f.name, value(ty, i)?)
            }
        })
    }
}

/// Engine-Felder von `VS_INPUT` aus dem Vertex.
const VERTEX_IN: [(&str, &str); 9] = [
    ("position", "inp.position"),
    ("normal", "inp.normal"),
    ("tangent", "vec4f(inp.tangent.xyz, -inp.tangent.w)"),
    ("texCoords0", "gsl_flip(inp.uv)"),
    ("texCoords1", "gsl_flip(inp.uv1)"),
    ("texCoords2", "gsl_flip(inp.uv23.xy)"),
    ("texCoords3", "gsl_flip(inp.uv23.zw)"),
    ("color", "inp.paint"),
    ("generic", "inp.generic"),
];

/// Engine-Felder von `VS_OUTPUT` im Pixel-Shader.
const FRAGMENT_IN: [(&str, &str); 11] = [
    ("position", "in.clip"),
    ("defaultTexCoords", "gsl_flip(in.uv)"),
    ("worldNormal", "n0"),
    ("worldTangent", "gsl_tangent(in, n0)"),
    ("worldPosition", "(in.world_pos - cam.position.xyz)"),
    ("vertexColor", "in.vertex_color"),
    ("screenPos", "gsl_screen(in.clip)"),
    ("screenPosZ", "(in.clip.z / max(in.clip.w, 1e-9))"),
    ("screenPosW", "(1.0 / max(in.clip.w, 1e-9))"),
    ("vertToEyeVector", "(cam.position.xyz - in.world_pos)"),
    ("vertToEyeVectorProjDistance", "(1.0 / max(in.clip.w, 1e-9))"),
];

/// Interpolator-Komponenten für eigene `VS_OUTPUT`-Felder (16 interpoliert, 4 flach), siehe `MeshOut`.
const POOL: [&str; 16] = [
    "gsl0.x", "gsl0.y", "gsl0.z", "gsl0.w", "gsl1.x", "gsl1.y", "gsl1.z", "gsl1.w", "local_pos.x", "local_pos.y",
    "local_pos.z", "local_normal.x", "local_normal.y", "local_normal.z", "uv1.x", "uv1.y",
];
const FLAT: [&str; 4] = ["sections.x", "sections.y", "sections.z", "sections.w"];

/// Im übersetzten Pixel-Shader gelesene Komponenten des Felds `name` (Bitmaske; alle, wenn ohne Swizzle gelesen).
fn used_components(tokens: &[syntax::Tok], name: &str) -> u8 {
    use syntax::Tok::{Ident, Punct};
    let mut mask = 0u8;
    for (i, w) in tokens.windows(2).enumerate() {
        if !matches!((&w[0], &w[1]), (Punct("."), Ident(b)) if b == name) {
            continue;
        }
        match (tokens.get(i + 2), tokens.get(i + 3)) {
            (Some(Punct(".")), Some(Ident(s))) if !s.is_empty() && s.len() <= 4 && s.chars().all(|c| "xyzw".contains(c)) => {
                for c in s.chars() {
                    mask |= 1 << "xyzw".find(c).unwrap();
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

/// Eigene `VS_OUTPUT`-Felder auf die Interpolatoren verteilen.
fn pack_outputs(fields: &[(String, Ty)], tokens: &[syntax::Tok]) -> Result<Packing, String> {
    let (mut pi, mut fi) = (0, 0);
    let mut pack = String::new();
    let mut unpack = String::new();
    for (name, t) in fields {
        let (elems, t): (Vec<String>, &Ty) = match t {
            Ty::Array(t, n) => ((0..*n).map(|i| format!("[{i}]")).collect(), t),
            t => (vec![String::new()], t),
        };
        let Ty::Num(sc, n) = t else { return Err(t!("VS_OUTPUT {name}: type {}", t.wgsl())) };
        let (sc, n) = (*sc, *n);
        let w = format!("f_{name}");
        let used = if elems.len() > 1 { 0xf } else { used_components(tokens, &w) };
        for el in elems {
            let mut parts = Vec::new();
            for c in 0..n as usize {
                let comp = if n == 1 { String::new() } else { format!(".{}", &"xyzw"[c..c + 1]) };
                let from = format!("o.{w}{el}{comp}");
                if used & (1 << c) == 0 {
                    parts.push(format!("{}()", Ty::Num(sc, 1).wgsl()));
                } else if sc == Sc::F {
                    let slot = POOL.get(pi).ok_or_else(|| t!("Too many interpolators for VS_OUTPUT ({name})"))?;
                    pi += 1;
                    pack += &format!("    (*out).{slot} = {from};\n");
                    parts.push(format!("in.{slot}"));
                } else {
                    let slot = FLAT.get(fi).ok_or_else(|| t!("Too many flat interpolators for VS_OUTPUT ({name})"))?;
                    fi += 1;
                    let (p, u) = match sc {
                        Sc::I => (format!("bitcast<f32>({from})"), format!("bitcast<i32>(in.{slot})")),
                        Sc::U => (format!("bitcast<f32>({from})"), format!("bitcast<u32>(in.{slot})")),
                        _ => (format!("select(0.0, 1.0, {from})"), format!("(in.{slot} > 0.5)")),
                    };
                    pack += &format!("    (*out).{slot} = {p};\n");
                    parts.push(u);
                }
            }
            unpack += &format!("    l_In.f_vs.{w}{el} = {}({});\n", t.wgsl(), parts.join(", "));
        }
    }
    Ok(Packing { pack, unpack })
}

// ---------------------------------------------------------------------------------------------------------
// Übersetzung

/// Übersetzt einen Shader in der Variante und Texturbelegung eines Materials.
pub fn compile(
    xml: &ShaderXml,
    r: &ResolvedShader,
    m: MaterialInput,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Arc<crate::gsl::Program>, String> {
    let lod = xml.lod_levels.first().ok_or(t!("LodLevel missing"))?;
    if let Some(kind) = xml.attributes.iter().find(|a| a.0 == "shaderType").map(|a| a.1.as_str()) {
        // FOLIAGE-Shader haben einen Zweig für gewöhnliche Meshes, die übrigen brauchen Geometrie der Engine.
        if kind != "FOLIAGE" {
            return Err(t!("shaderType {kind}: geometry is only created in the engine"));
        }
    }
    // Parameter je Shape deklariert die Engine aus der XML.
    let per_instance: String = xml
        .parameters
        .iter()
        .filter(|p| p.per_shape_instance && r.param(&p.name).is_some())
        .map(|p| format!("float{} {};\n", p.kind.components(), if p.target.is_empty() { &p.name } else { &p.target }))
        .collect();
    let inject = |position: &str| -> String {
        if position == "PER_SHAPE_INSTANCE_PARAMETERS" {
            return per_instance.clone();
        }
        lod.code_injections.iter().filter(|c| c.position == position).map(|c| format!("{}\n", c.code)).collect()
    };
    let blended = r.defines.iter().any(|d| d == "ALPHA_BLENDED");
    let mut defines = engine_defines(r, m, blended);
    // Unbekannte Variante (z. B. FS22-Namen wie `colorMask` im Basegame): Basisvariante [Hypothese, wie GE].
    let variation = r.variation.as_deref().and_then(|v| xml.variation(v)).and_then(|v| v.code.as_deref());
    // Erster Durchlauf mit allen Einfügepunkten, danach nur mit denen, die in dieser Variante Code enthalten.
    let mut all = defines.clone();
    all.extend(lod.code_injections.iter().map(|c| format!("HAS_{}", c.position)));
    let first = run(&all, variation, read, &inject)?;
    defines.extend(first.filled.iter().map(|p| format!("HAS_{p}")));
    let mut source = Source { pre: run(&defines, variation, read, &inject)?, omitted: Vec::new() };
    source.pre.asked.extend(first.asked);
    source.omitted = leftovers(xml, &mut source.pre)?;
    let pre = &source.pre;
    let blended = pre.defined("ALPHA_BLENDED");
    let own = pre.own.contains("ALPHA_TESTED") || r.defines.iter().any(|d| d == "ALPHA_TESTED");
    let mut alpha_test = match lod.alpha_force_mode.as_deref() {
        _ if blended || !pre.defined("ALPHA_TESTED") => AlphaTest::Off,
        Some("use") => AlphaTest::Always,
        Some("ignore") => AlphaTest::Off,
        _ if own => AlphaTest::Always,
        _ => AlphaTest::Auto,
    };

    let arrays = ["ALBEDO_MAP_TYPE", "NORMAL_MAP_TYPE", "GLOSS_MAP_TYPE", "EMISSIVE_MAP_TYPE"];
    let arrays = arrays.iter().filter(|d| pre.defined(d)).map(|d| d.to_string()).collect();
    let mut engine = Engine { resolved: r, xml, arrays, maps: Vec::new(), notes: Vec::new(), terrain: false, scene: false };
    let mut em = Emitter::new(&mut engine);
    for (stage, text) in &pre.out {
        let items = syntax::library(&lex(text)?)?;
        em.add(items, match stage {
            Stage::Shared => None,
            Stage::Vertex => Some(true),
            Stage::Fragment => Some(false),
        });
    }

    em.vertex = true;
    let vertex = em.entry("bgVertex")?;
    let vertex_items = em.items.len();
    em.vertex = false;
    let fragment = em.entry("bgFragment")?;
    // `clip` im Shader braucht den Ausschnitt-Pass, auch ohne Alpha-Test.
    let cutout = !blended && (alpha_test == AlphaTest::Always || em.clips);
    if cutout && alpha_test == AlphaTest::Auto {
        alpha_test = AlphaTest::Off;
    }
    let shadow = if cutout { Some(em.entry("bgShadow")?) } else { None };

    // ---------------------------------------------------------------- Interpolatoren
    let fs_text: String = em.items[vertex_items..].iter().map(|i| i.1.as_str()).collect();
    let fs_tokens = lex(&fs_text)?;
    em.mark_used("FS_INPUT", false, "vs");
    for name in ["position", "defaultTexCoords", "worldNormal", "worldTangent", "worldPosition", "vertexColor"] {
        em.mark_used("VS_OUTPUT", true, name);
    }
    let mut custom = Vec::new();
    let mut fs_in = String::new();
    for f in em.used_fields("VS_OUTPUT", false) {
        match FRAGMENT_IN.iter().find(|x| x.0 == f.name) {
            Some((n, v)) => fs_in += &format!("    l_In.f_vs.f_{n} = {v};\n"),
            None => {
                em.mark_used("VS_OUTPUT", true, &f.name);
                custom.push((f.name.clone(), em.array_type(&f.ty, f.array)?));
            }
        }
    }
    if em.used_fields("FS_INPUT", false).iter().any(|f| f.name == "frontFacing") {
        fs_in += "    l_In.f_frontFacing = front;\n";
    }
    let packing = pack_outputs(&custom, &fs_tokens)?;

    // ---------------------------------------------------------------- Parameter
    let mut slots = Slots { xml, resolved: r, names: Vec::new() };
    let mut inputs = Vec::new();
    let mut notes = Vec::new();
    for is_vertex in [true, false] {
        em.vertex = is_vertex;
        let s = if is_vertex { "v" } else { "f" };
        let mut object = format!("fn gsl_object_{s}(m: Material) -> S_ObjectParameters_{s} {{\n    var o: S_ObjectParameters_{s};\n");
        for f in em.used_fields("ObjectParameters", is_vertex) {
            if f.name == "smp" {
                for g in em.used_fields("SharedMaterialParameters", is_vertex) {
                    let refraction = |i: usize| format!("{:?}", f32::from_bits(m.refraction.unwrap_or_default()[i]));
                    let value = match g.name.as_str() {
                        "cRefractionBumpScale" => refraction(0),
                        "cRefractionCoeff" => refraction(1),
                        // Bump-Tiefe des Materials mal Umrechnungsfaktor der Engine
                        _ => "m.pbr.w * 0.035".into(),
                    };
                    object += &format!("    o.f_smp.f_{} = {value};\n", g.name);
                }
                continue;
            }
            let ty = em.array_type(&f.ty, f.array)?;
            object += &slots.fill("o", &f, &ty, false)?;
        }
        let mut instance = format!(
            "fn gsl_instance_{s}(m: Material, inst: Instance, index: u32) -> S_PerInstanceParameters_{s} {{\n    var o: S_PerInstanceParameters_{s};\n"
        );
        for f in em.used_fields("PerInstanceParameters", is_vertex) {
            instance += &match f.name.as_str() {
                "modelMatrix" | "prevModelMatrix" => format!("    o.f_{} = gsl_model(inst);\n", f.name),
                "objectID" => "    o.f_objectID = i32(index);\n".into(),
                "visibility" => format!("    o.f_visibility = select(1.0, 0.0, (inst.params.w & {}u) != 0u);\n", crate::gsl::CONDITION_FAILED),
                n => {
                    if crate::gsl::instance_slot(n).is_none() {
                        notes.push(t!("Value per shape for {n} (shows the material value)"));
                    }
                    let ty = em.array_type(&f.ty, f.array)?;
                    slots.fill("o", &f, &ty, true)?
                }
            };
        }
        for (name, text) in [(format!("gsl_object_{s}"), object), (format!("gsl_instance_{s}"), instance)] {
            inputs.push((name, text + "    return o;\n}\n"));
        }
    }
    let uses_instance = !em.used_fields("PerInstanceParameters", false).is_empty();
    let vs_in: String = em
        .used_fields("VS_INPUT", true)
        .iter()
        .filter_map(|f| VERTEX_IN.iter().find(|x| x.0 == f.name))
        .map(|(n, v)| format!("    l_In.f_{n} = {v};\n"))
        .collect();

    // ---------------------------------------------------------------- WGSL
    let mut items = em.struct_items()?;
    items.append(&mut em.items);
    items.extend(inputs);
    items.push((
        "gsl_vs".into(),
        format!(
            "fn gsl_vs(inp: MeshIn, inst: Instance, index: u32, out: ptr<function, MeshOut>) {{
    gsl_mat = inst.params.x;
    let mat = materials[inst.params.x];
    var l_In: S_VS_INPUT_v;
{vs_in}    let o = {vertex}(l_In, gsl_instance_v(mat, inst, index), gsl_object_v(mat));
    (*out).clip = o.f_position;
    (*out).world_pos = o.f_worldPosition + cam.position.xyz;
    (*out).normal = o.f_worldNormal;
    (*out).tangent = vec4f(o.f_worldTangent.xyz, -o.f_worldTangent.w);
    (*out).uv = gsl_flip(o.f_defaultTexCoords);
    (*out).vertex_color = o.f_vertexColor;
{}}}
",
            packing.pack
        ),
    ));
    let instance = if uses_instance {
        "    let index = in.debug_id & 0x03ffffffu;\n    let l_instance = gsl_instance_f(mat, instances[index], index);\n"
    } else {
        "    var l_instance: S_PerInstanceParameters_f;\n"
    };
    let input = format!(
        "    gsl_begin(in, front, mode);
    let mat = materials[in.material];
    let n0 = normalize(in.normal);
    var l_In: S_FS_INPUT_f;
{fs_in}{}{instance}",
        packing.unpack
    );
    items.push((
        "gsl_fs".into(),
        format!(
            "fn gsl_fs(in: MeshOut, front: bool, mode: u32) -> vec4f {{
{input}    gsl_begin_light(in, front);
    return gsl_end(in, front, mode, {fragment}(l_In, l_instance, gsl_object_f(mat)));
}}
"
        ),
    ));
    if let Some(shadow) = &shadow {
        items.push((
            "gsl_shadow".into(),
            format!(
                "fn gsl_shadow(in: MeshOut) {{
    let front = true;
    let mode = 1u;
{input}    {shadow}(l_In, l_instance, gsl_object_f(mat));
}}
"
            ),
        ));
    }
    drop(em);
    if let Some(name) = &shadow {
        // Der Schattenpass bindet kein Terrain. Es verändert dort nur Farben, der Ausschnitt bleibt gleich.
        for (_, text) in items.iter_mut().filter(|i| i.0 == *name) {
            *text = text.replace("gsl_terrain_", "gsl_no_terrain_");
        }
    }
    if engine.terrain && engine.scene {
        return Err(t!("Terrain query and refraction in one material are not supported").into());
    }
    let mut omitted = source.omitted;
    omitted.append(&mut engine.notes);
    omitted.extend(notes);
    omitted.dedup();
    let generic = Generic { items, shadow: shadow.is_some(), blended };
    let program = Arc::new(crate::gsl::Program::generic(generic, slots.names, engine.maps, cutout, alpha_test, omitted, [engine.terrain, engine.scene]));
    // Eigener Thread: Aufrufer ist auch der Hauptthread mit nur 1 MB Stapelspeicher.
    std::thread::scope(|s| {
        let check = || crate::gsl::validate_programs(std::slice::from_ref(&program));
        let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, check).map_err(|e| e.to_string())?;
        thread.join().unwrap_or_else(|_| Err(t!("Check of the translated shader aborted").into()))
    })?;
    Ok(program)
}

// ---------------------------------------------------------------------------------------------------------
// Zusammenbau im Mesh-Shader

/// Verteiler und Quelltext aller allgemeinen Programme eines Mesh-Shaders.
pub(crate) struct Assembled {
    pub code: String,
    pub vertex: String,
    pub opaque: String,
    pub blend: String,
    pub shadow: String,
}

/// WGSL aller allgemeinen Programme: gemeinsame Bausteine nur einmal (gleicher Text nach Umbenennung).
pub(crate) fn assemble(programs: &[(usize, &Generic)], bindless: bool) -> Assembled {
    let mut code = String::from(include_str!("../shaders/gsl_host.wgsl"));
    code += if bindless { include_str!("../shaders/gsl_tex.wgsl") } else { TEX_NONE };
    let uses = |word: &str| programs.iter().any(|(_, g)| g.items.iter().any(|i| i.1.contains(word)));
    if uses("gsl_terrain_") {
        code += TERRAIN;
    }
    if uses("gsl_scene(") {
        code += SCENE;
    }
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
                    code += &rename(text, &m);
                    seen.insert(canon, g.clone());
                    g
                }
            };
            names.insert(local.clone(), global);
        }
        let id = format!("{}u", idx + 1);
        for (k, name) in ["gsl_vs", "gsl_fs", "gsl_fs", "gsl_shadow"].iter().enumerate() {
            // Pixel-Shader nur in den Pässen des Materials: deckend/Ausschnitt (1) bzw. Blending (2).
            if (k == 1 && g.blended) || (k == 2 && !g.blended) {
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
    // („no storage type for block output“). discard nur im Einstiegspunkt: FXC lehnt es in Funktionen mit
    // Rückgabewert ab (X3507).
    let pixel = |f: &str| format!("let c = {f}(in, front, mode); if gsl_kill {{ discard; }} return c;");
    Assembled {
        code,
        vertex: dispatch("materials[inst.params.x].gsl.x", &cases[0], |f| format!("{f}(in, inst, visible[input.instance], &out);")),
        opaque: dispatch("materials[in.material].gsl.x", &cases[1], pixel),
        blend: dispatch("materials[in.material].gsl.x", &cases[2], pixel),
        shadow: dispatch("mat.gsl.x", &cases[3], |f| format!("{f}(in); if gsl_kill {{ discard; }} return;")),
    }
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
    let mut at = 0;
    for (s, e) in pre::words(text) {
        if let Some(x) = map.get(&text[s..e]) {
            out += &text[at..s];
            out += x;
            at = e;
        }
    }
    out += &text[at..];
    out
}

/// Abfragen des Terrains unter einer Position relativ zur Kamera. `gsl_ground` stellt `gsl.rs` bereit. Mehrere Werte
/// derselben Stelle kosten nur eine Abfrage.
const TERRAIN: &str = r#"
var<private> gsl_ground_at: vec3f = vec3f(3.4e38);
var<private> gsl_ground_value: GslGround;

fn gsl_terrain_at(p: vec3f) -> GslGround {
    if any(p != gsl_ground_at) {
        gsl_ground_at = p;
        gsl_ground_value = gsl_ground(p + cam.position.xyz, gsl_world_dx, gsl_world_dy);
    }
    return gsl_ground_value;
}

fn gsl_terrain_normal(p: vec3f) -> vec3f { return gsl_terrain_at(p).normal; }
fn gsl_terrain_diffuse(p: vec3f) -> vec3f { return gsl_terrain_at(p).color; }
fn gsl_terrain_rough(p: vec3f) -> f32 { return gsl_terrain_at(p).roughness; }
// Wie in terrain.wgsl: mapUS hat überall 0,9 plus Rauheit.
fn gsl_terrain_porosity(p: vec3f) -> f32 { return 0.9 + gsl_terrain_at(p).roughness; }
fn gsl_terrain_height(p: vec3f, displaced: f32) -> f32 {
    let g = gsl_terrain_at(p);
    return g.height + g.displacement * displaced;
}
fn gsl_terrain_above(p: vec3f, displaced: f32) -> f32 {
    return p.y + cam.position.y - gsl_terrain_height(p, displaced);
}

fn gsl_no_terrain_normal(p: vec3f) -> vec3f { return vec3f(0.0, 1.0, 0.0); }
fn gsl_no_terrain_diffuse(p: vec3f) -> vec3f { return vec3f(0.0); }
fn gsl_no_terrain_rough(p: vec3f) -> f32 { return 1.0; }
fn gsl_no_terrain_porosity(p: vec3f) -> f32 { return 1.0; }
fn gsl_no_terrain_height(p: vec3f, displaced: f32) -> f32 { return -1e4; }
fn gsl_no_terrain_above(p: vec3f, displaced: f32) -> f32 { return 1e4; }
"#;

/// Deckende Szene hinter der Fläche, Bildschirmkoordinate mit V nach oben. Gruppe 2 wie im Wasserpass.
const SCENE: &str = r#"
@group(2) @binding(0) var gsl_scene_color: texture_2d<f32>;

fn gsl_scene(uv: vec2f) -> vec4f {
    let inset = 0.5 / vec2f(textureDimensions(gsl_scene_color));
    return vec4f(textureSampleLevel(gsl_scene_color, tex_sampler, clamp(gsl_flip(uv), inset, 1.0 - inset), 0.0).rgb, 1.0);
}
"#;

/// Ohne Textur-Binding-Array: Material-Texturen als Farben, Custom-Maps weiß.
const TEX_NONE: &str = r#"
fn gsl_sample(k: u32, uv: vec2f) -> vec4f {
    return gsl_neutral(k);
}

fn gsl_sample_grad(k: u32, uv: vec2f, dx: vec2f, dy: vec2f) -> vec4f {
    return gsl_neutral(k);
}

fn gsl_sample_level(k: u32, uv: vec2f, lod: f32) -> vec4f {
    return gsl_neutral(k);
}

fn gsl_sample_layer(k: u32, uv: vec2f, layer: f32) -> vec4f {
    return gsl_neutral(k);
}

fn gsl_sample_layer_grad(k: u32, uv: vec2f, layer: f32, dx: vec2f, dy: vec2f) -> vec4f {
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

fn gsl_tex_mips(k: u32) -> u32 {
    return 1u;
}
"#;

#[cfg(test)]
mod tests;
