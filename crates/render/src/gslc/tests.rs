//! Tests der GSL-Übersetzung. Basegame-Tests laufen nur mit installiertem FS25 (`--ignored`).
use super::*;
use assets::shader_xml::{self, resolve, MaterialShaderInput};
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
    let read = move |name: &str| if name == "lib.gsl" { Ok(lib.to_string()) } else { Err(format!("{name} missing")) };
    compile(&xml, &r, MaterialInput::default(), &read)
}

#[test]
fn only_time_dependent_shaders_need_animation() {
    assert!(!mini(MINI, "float3 scale(float3 c) { return c * 0.5; }").unwrap().uses_time());
    assert!(mini(MINI, "float3 scale(float3 c) { return c * cTime_s; }").unwrap().uses_time());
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
    assert!(a.omitted.is_empty() && b.omitted.is_empty());
    // Unbekannte Einfügepunkte: ein Zusatz im Pixel-Shader entfällt und wird genannt, fehlende Geometrie nicht.
    let d = mini(&MINI.replace("POST_DIFFUSE_COLOR_FS", "NEW_ENGINE_POSITION_FS"), lib).unwrap();
    assert_eq!(d.omitted, ["Insertion point NEW_ENGINE_POSITION_FS"]);
    let e = mini(&MINI.replace("POST_SET_TEXCOORDS_VS", "NEW_POSITION_VS"), lib).unwrap_err();
    assert!(e.contains("NEW_POSITION_VS"), "{e}");
    // Liefert der unbekannte Punkt Werte, auf die sich anderer Code verlässt, wäre das Bild falsch.
    let e = mini(&MINI.replace("START_FS", "NEW_START_FS"), lib).unwrap_err();
    assert!(e.contains("NEW_START_FS") && e.contains("gColor"), "{e}");
    crate::gsl::validate_programs(&[a, b, c]).unwrap();
}

/// Ohne Diffuse Map liefert die Emissive Map das Alpha (glowShader `additive_colorScale`, Testszene T14a Kugel 21).
#[test]
fn alpha_comes_from_the_emissive_map_without_a_diffuse_map() {
    let alpha = |maps| {
        let xml = ShaderXml::parse(MINI).unwrap();
        let r = resolve(&xml, &MaterialShaderInput { variation: None, parameters: &[], custom_maps: &[("detail".into(), 1)], alpha_blending: true });
        let p = compile(&xml, &r, maps, &|_| Ok("float3 scale(float3 c) { return c; }".to_string())).unwrap();
        let text: String = p.generic.as_ref().unwrap().items.iter().map(|i| i.1.clone()).collect();
        // 3 = Emissive Map
        text.matches("gsl_sample(3u").count()
    };
    let emissive = MaterialInput { emissive: true, ..Default::default() };
    assert_eq!(alpha(MaterialInput { albedo: true, ..emissive }) + 1, alpha(emissive));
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
            for maps in [MaterialInput { albedo: true, normal: true, gloss: true, emissive: false, refraction: None }, MaterialInput::default()] {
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
    let mut omitted = reasons.clone();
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
                let maps = MaterialInput { albedo: true, normal: true, gloss: true, emissive: false, refraction: None };
                count += 1;
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile(&xml, &r, maps, &read)));
                match r.unwrap_or_else(|_| Err("Absturz des Übersetzers".into())) {
                    Ok(p) => {
                        ok += 1;
                        for o in &p.omitted {
                            omitted.entry(o.clone()).or_default().insert(name.clone());
                        }
                    }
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
    for (what, shaders) in &omitted {
        eprintln!("ohne {what}: {shaders:?}");
    }
    eprintln!("{full}/{} Shader vollständig, {ok_all}/{count_all} Konfigurationen", files.len());
}

/// Rechenregeln der Sprache: GSL-Funktionsrümpfe und das Ergebnis, das HLSL liefert.
const SEMANTICS: [(&str, [f32; 4]); 22] = [
    // Matrizen: Zeilen im Konstruktor, m[zeile][spalte], mul von links und rechts
    ("float2x2 m = float2x2(1, 2, 3, 4); return float4(m[0][1], m[1][0], m[0].y, m[1].x);", [2.0, 3.0, 2.0, 3.0]),
    ("float2x2 m = float2x2(1, 2, 3, 4); return float4(mul(m, float2(1, 10)), mul(float2(1, 10), m));", [21.0, 43.0, 31.0, 42.0]),
    ("float3x4 m = float3x4(1,2,3,4, 5,6,7,8, 9,10,11,12); return float4(mul(m, float4(0,0,0,1)), ((float3x3)m)[2][0]);", [4.0, 8.0, 12.0, 9.0]),
    ("float3x3 m = (float3x3)0; m[1] = float3(1, 2, 3); m[0][2] = 7; m[2].xy = float2(8, 9); return float4(m[1].z, m[0].z, m[2].xy);", [3.0, 7.0, 8.0, 9.0]),
    ("float3x3 m = transpose(float3x3(float3(1,2,3), float3(4,5,6), float3(7,8,9))); return float4(m[0], m[2][1]);", [1.0, 4.0, 7.0, 6.0]),
    ("float4x4 m = inverse(float4x4(2,0,0,3, 0,4,0,5, 0,0,5,6, 0,0,0,1)); return mul(m, float4(7, 13, 16, 1));", [2.0, 2.0, 2.0, 1.0]),
    // Ganzzahlen, Reste, Umwandlungen
    ("int a = -7; return float4(a / 2, a % 3, fmod(-5.5, 2.0), int(-1.9));", [-3.0, -1.0, -1.5, -1.0]),
    ("uint m = 0x2Du; return float4((m >> 2) & 3U, m & 1u, 5 / 2, 5 / 2.0);", [3.0, 1.0, 2.0, 2.5]),
    ("float3 c = float3(0.2, 1.0, 3.0); return float4((int3)c, (float)(c.x > 0.5) + (c.y > 0.5));", [0.0, 1.0, 3.0, 1.0]),
    ("bool b = 3; float x = (1 < 2) * 4; return float4(b, !b, x, -(2 > 1));", [1.0, 0.0, 4.0, -1.0]),
    // Swizzles und Splat
    ("float4 v = float4(1, 2, 3, 4); v.zx = v.xy; v.w += 1; return v;", [2.0, 2.0, 1.0, 5.0]),
    ("float3 v = 2; v.yz *= float2(3, 4); float s = 5; return float4(v, s.xxx.y);", [2.0, 6.0, 8.0, 5.0]),
    ("float4 v = 0; v.xyz[1] = 3; v.ba = v.gr + 1; return v;", [0.0, 3.0, 4.0, 1.0]),
    // Auswahl, Reihenfolge, ++/--
    ("float2 a = float2(1, 5) > 2 ? float2(10, 20) : 0; int i = 3; int j = i++ * 2; return float4(a, i, j);", [0.0, 20.0, 4.0, 6.0]),
    ("float a, b, c; a = b = c = 4; b -= 1; return float4(a, b, c, 1);", [4.0, 3.0, 4.0, 1.0]),
    // out, inout, Referenzen, Überladung, Standardwerte
    ("float s = 1, c; add(s, 2, c); float2 p = 0; add(p.y, 5, p.x); return float4(s, c, p);", [3.0, 6.0, 10.0, 5.0]),
    ("Pair q = pair(3); bump(q); bump(q); Pair r = q; r.a = 9; return float4(q.a, q.b.y, peek(q), r.a);", [5.0, 3.0, 5.0, 9.0]),
    ("return float4(kind(1.0), kind(float2(1, 1)), kind(float3(1, 1, 1)), scaled(2));", [1.0, 2.0, 3.0, 6.0]),
    // Schleifen, switch, Arrays, Konstanten
    ("float s = 0; for (int i = 0, j = 9; i < 10; i++, j--) { if (i == 2) continue; if (i == 5) break; s += j; } return float4(s, 0, 0, 0);", [28.0, 0.0, 0.0, 0.0]),
    ("int n = 0; do { n += 2; } while (n < 5); while (n > 4) n--; float r = 0; switch (n) { case 1: case 4: r = 7; break; default: r = 1; } return float4(n, r, table[n - 3].y, table[1][0]);", [4.0, 7.0, 4.0, 3.0]),
    // Eingebaute Funktionen
    ("float s, c; sincos(0.0, s, c); return float4(s, c, frac(-0.25), lerp(float2(1, 2), 3, 0.5).y);", [0.0, 1.0, 0.75, 2.5]),
    ("return float4(asfloat(asuint(1.5)), isnan(sqrt(-globalOne)) ? 1 : 0, any(float2(0, 2)), all(float2(0, 2)));", [1.5, 1.0, 1.0, 0.0]),
];

const SEMANTICS_LIB: &str = "
struct Pair { float a; float2 b; };
static const float2 table[2] = { float2(1, 4 - 0), float2(3, 4) };
static float globalOne = 1.0;
void add(inout float a, float b, out float twice) { a += b; twice = a * 2; }
Pair pair(float x) { Pair p; p.a = x; p.b = float2(x, 1); return p; }
void bump(Pair& p) { p.a += 1; p.b.y++; }
float peek(Pair& p) { return p.a; }
float kind(float x) { return 1; }
float kind(float2 x) { return 2; }
float kind(float3 x) { return 3; }
float scaled(float x, float f = 3) { return x * f; }
";

#[test]
#[ignore = "benötigt wgpu-Adapter"]
fn language_semantics_gpu() {
    let n = SEMANTICS.len();
    let mut source = SEMANTICS_LIB.to_string();
    for (i, (body, _)) in SEMANTICS.iter().enumerate() {
        source += &format!("float4 case{i}() {{ {body} }}\n");
    }
    let xml = ShaderXml::parse(MINI).unwrap();
    let resolved = resolve(&xml, &MaterialShaderInput::default());
    let mut engine = Engine { resolved: &resolved, xml: &xml, arrays: vec![], maps: vec![], notes: vec![], terrain: false, scene: false };
    let mut em = Emitter::new(&mut engine);
    em.add(syntax::library(&lex(&source).unwrap()).unwrap(), None);
    let mut main = String::new();
    for (i, (body, _)) in SEMANTICS.iter().enumerate() {
        let f = em.entry(&format!("case{i}")).unwrap_or_else(|e| panic!("{body}\n{e}"));
        main += &format!("    result[{i}] = {f}();\n");
    }
    let structs = em.struct_items().unwrap();
    let host = include_str!("../shaders/gsl_host.wgsl");
    let inverse = &host[host.find("fn gsl_inverse").unwrap()..];
    let mut wgsl: String = structs.iter().chain(&em.items).map(|i| i.1.as_str()).collect();
    wgsl += &inverse[..inverse.find("\n}").unwrap() + 2];
    wgsl += &format!("\n@group(0) @binding(0) var<storage, read_write> result: array<vec4f, {n}>;\n@compute @workgroup_size(1)\nfn main() {{\n{main}}}\n");

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(wgsl.into()) });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let size = (n * 16) as u64;
    let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
    let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: out.as_entire_binding() }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = read.slice(..).get_mapped_range().to_vec();
    let values: &[[f32; 4]] = bytemuck::cast_slice(&data);
    let wrong: Vec<String> = SEMANTICS
        .iter()
        .zip(values)
        .filter(|((_, e), v)| e.iter().zip(*v).any(|(a, b)| (a - b).abs() > 1e-4 || b.is_nan()))
        .map(|((body, e), v)| format!("{body}\n  erwartet {e:?}, gerechnet {v:?}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// HLSL wie unter DX12 (Naga), einschließlich Textur-Binding-Array.
fn to_hlsl(program: &Arc<crate::gsl::Program>) -> String {
    hlsl(&crate::gsl::mesh_source(true, std::slice::from_ref(program), false))
}

fn hlsl(source: &str) -> String {
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap();
    let mut options = naga::back::hlsl::Options { fake_missing_bindings: true, ..Default::default() };
    for (_, v) in module.global_variables.iter() {
        if let (Some(b), naga::TypeInner::BindingArray { .. }) = (v.binding, &module.types[v.ty].inner) {
            options.binding_map.insert(b, naga::back::hlsl::BindTarget { binding_array_size: Some(64), space: 9, ..Default::default() });
        }
    }
    let pipeline = naga::back::hlsl::PipelineOptions::default();
    let mut out = String::new();
    naga::back::hlsl::Writer::new(&mut out, &options, &pipeline).write(&module, &info, None).unwrap();
    out
}

#[test]
fn programs_convert_to_hlsl() {
    assert!(to_hlsl(&mini(MINI, "float3 scale(float3 c) { return c * 0.5; }").unwrap()).contains("fs_mesh"));
}

/// Wie [`programs_convert_to_hlsl`] für die Basisvarianten des Basegames; `HLSL_OUT=<Ordner>` schreibt die Dateien
/// (zum Prüfen mit fxc/dxc).
#[test]
#[ignore = "benötigt das Basegame"]
fn basegame_programs_convert_to_hlsl() {
    let Some(base) = basegame() else { return };
    let only = std::env::var("SHADER_ONLY").ok();
    for entry in std::fs::read_dir(base.join("data/shaders")).unwrap().flatten() {
        let path = entry.path();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        if path.extension().is_none_or(|e| e != "xml") || only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        let xml = ShaderXml::load(&path).unwrap();
        let custom: Vec<(String, u32)> = xml.textures.iter().map(|t| (t.name.clone(), 1)).collect();
        let r = resolve(&xml, &MaterialShaderInput { variation: None, parameters: &[], custom_maps: &custom, alpha_blending: false });
        let maps = MaterialInput { albedo: true, normal: true, gloss: true, emissive: false, refraction: None };
        let Ok(program) = compile(&xml, &r, maps, &reader(&base, &path)) else { continue };
        eprintln!("{name}");
        let hlsl = to_hlsl(&program);
        if let Some(dir) = std::env::var_os("HLSL_OUT") {
            std::fs::write(Path::new(&dir).join(format!("{name}.hlsl")), &hlsl).unwrap();
        }
    }
}

/// Basisshader mit einheitlichen Zeilenenden: Git liefert die Datei unter Windows mit CRLF aus.
fn base_text() -> String {
    BASE.replace("\r\n", "\n")
}

/// Stelle eines Einfügepunkts im Ablauf von `bgFragment`; liegt er in einer Funktion, zählt deren Aufruf.
fn fragment_order(position: &str) -> Option<usize> {
    let base = base_text();
    let start = base.find("float4 bgFragment(")?;
    let body = &base[start..start + base[start..].find("\n}")?];
    let inject = format!("@inject {position}\n");
    if let Some(at) = body.find(&inject) {
        return Some(at);
    }
    let at = base.find(&inject)?;
    let head = base[..at].rfind("\n{")?;
    let line = base[..base[..head].rfind('(')?].rfind('\n')?;
    let name = base[line..].split('(').next()?.split_whitespace().last()?.to_string();
    body.find(&format!("{name}("))
}

/// Schreibt ein Shader `globals.x` in einem Einfügepunkt und liest es nur in einem anderen, muss der erste im
/// Basisshader vorher kommen. Über alle Basegame-Shader und Varianten.
#[test]
#[ignore = "benötigt das Basegame"]
fn base_shader_order_matches_data_flow() {
    let Some(base) = basegame() else { return };
    let mut pairs: std::collections::BTreeMap<(String, String), BTreeSet<String>> = Default::default();
    for entry in std::fs::read_dir(base.join("data/shaders")).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "xml") {
            continue;
        }
        let xml = ShaderXml::load(&path).unwrap();
        if xml.attributes.iter().any(|a| a.0 == "shaderType") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let read = reader(&base, &path);
        for v in std::iter::once(None).chain(xml.variations.iter().map(|v| Some(v.name.as_str()))) {
            let r = resolve(&xml, &MaterialShaderInput { variation: v, parameters: &[], custom_maps: &[], alpha_blending: false });
            let maps = MaterialInput { albedo: true, normal: true, gloss: true, emissive: false, refraction: None };
            let mut access = Vec::new();
            for c in &xml.lod_levels[0].code_injections {
                let inject = |_: &str| String::new();
                let Ok(mut pre) = run(&engine_defines(&r, maps, false), None, &read, &inject) else { continue };
                if !c.position.ends_with("_FS") || c.position.starts_with("LIB_") || pre.run(&c.code).is_err() {
                    continue;
                }
                access.push((c.position.clone(), globals_access(&pre.out.last().unwrap().1)));
            }
            for (a, (writes, _)) in &access {
                for (b, (own, reads)) in &access {
                    if a != b && writes.iter().any(|g| reads.contains(g) && !own.contains(g)) {
                        pairs.entry((a.clone(), b.clone())).or_default().insert(name.clone());
                    }
                }
            }
        }
    }
    assert!(pairs.len() > 15, "{} Abhängigkeiten gefunden", pairs.len());
    let wrong: Vec<String> = pairs
        .iter()
        .filter_map(|((a, b), shaders)| {
            let (x, y) = (fragment_order(a)?, fragment_order(b)?);
            (x >= y).then(|| format!("{a} muss vor {b} stehen: {shaders:?}"))
        })
        .collect();
    let known = pairs.keys().filter(|(a, b)| fragment_order(a).is_some() && fragment_order(b).is_some()).count();
    eprintln!("{known} von {} Abhängigkeiten geprüft", pairs.len());
    assert!(known > 15, "nur {known} Abhängigkeiten im Basisshader gefunden");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Reihenfolge der Einfügepunkte in der Engine (Verhalten von GE 10.0.14). Weicht der Basisshader ab, sieht ein
/// Shader an einer Stelle Werte, die er dort noch nicht oder nicht mehr sehen dürfte.
#[test]
fn insertion_points_follow_engine_order() {
    const FRAGMENT: [&str; 17] = [
        "START_FS",
        "SHARED_VARIABLES_FS",
        "BEFORE_PARALLAX_MAPPING_FS",
        "PARALLAX_MAPPING_FS",
        "GET_NORMAL_FS",
        "POST_DIFFUSE_COLOR_FS",
        "POST_GLOSS_COLOR_FS",
        "POST_CLEAR_COAT_FS",
        "POST_WETNESS_FS",
        "GET_ADJUSTED_WET_ROUGHNESS_FS",
        "POST_AMBIENT_OCCLUSION_FS",
        "POST_MATERIAL_PROPERTIES_FS",
        "ALPHA_FS",
        "POST_ALPHA_FS",
        "POST_LIGHTING_FS",
        "EMISSIVE_FS",
        "FINAL_POS_FS",
    ];
    let at: Vec<(&str, Option<usize>)> = FRAGMENT.iter().map(|p| (*p, fragment_order(p))).collect();
    for w in at.windows(2) {
        assert!(w[0].1.is_some() && w[0].1 < w[1].1, "{} muss vor {} stehen: {at:?}", w[0].0, w[1].0);
    }
    let base = base_text();
    let vertex = &base[base.find("VS_OUTPUT bgVertex(").unwrap()..];
    let at = ["START_VS", "START_POS_VS", "POST_GET_WORLD_POSE_VS", "POST_GET_POSE_VS", "POST_GET_NORMALS_VS", "POST_SET_TEXCOORDS_VS", "VS_END"]
        .map(|p| (p, vertex.find(&format!("@inject {p}\n"))));
    for w in at.windows(2) {
        assert!(w[0].1.is_some() && w[0].1 < w[1].1, "{} muss vor {} stehen: {at:?}", w[0].0, w[1].0);
    }
}

/// `facing` ist 0 bei frontaler Ansicht und 1 am Rand. Abgas- und Staubshader rechnen mit `1 - facing`.
#[test]
fn facing_is_zero_when_looking_straight_at_the_surface() {
    assert!(base_text().contains("float facing = 1.0 - saturate(dot(normal, viewDir));"));
    assert!(base_text().contains("return bias + (1.0 - bias) * pow(facing, power);"));
}

/// `buildingShader` blendet am Boden ins Terrain über. Ohne Terrain und im Schattenpass muss er trotzdem gültig sein.
#[test]
#[ignore = "benötigt das Basegame"]
fn building_shader_blends_into_the_terrain() {
    let Some(base) = basegame() else { return };
    let path = base.join("data/shaders/buildingShader.xml");
    let xml = ShaderXml::load(&path).unwrap();
    for variation in ["terrainSampleVT", "customParallax_terrainSampleVT"] {
        let custom: Vec<(String, u32)> = xml.textures.iter().map(|t| (t.name.clone(), 1)).collect();
        let r = resolve(&xml, &MaterialShaderInput { variation: Some(variation), parameters: &[], custom_maps: &custom, alpha_blending: false });
        let maps = MaterialInput { albedo: true, normal: true, gloss: true, ..Default::default() };
        let p = compile(&xml, &r, maps, &reader(&base, &path)).unwrap_or_else(|e| panic!("{variation}: {e}"));
        assert!(p.terrain && !p.scene, "{variation}");
        for terrain in [false, true] {
            hlsl(&crate::gsl::mesh_source(true, std::slice::from_ref(&p), terrain));
        }
    }
}

/// Mit `<Refractionmap>` liest ein durchsichtiges Material die Szene dahinter, ohne sie nicht.
#[test]
#[ignore = "benötigt das Basegame"]
fn refraction_reads_the_scene_behind() {
    let Some(base) = basegame() else { return };
    for name in ["exhaustShader", "streamShader", "waterfallShader", "vehicleShader"] {
        let path = base.join(format!("data/shaders/{name}.xml"));
        let xml = ShaderXml::load(&path).unwrap();
        let custom: Vec<(String, u32)> = xml.textures.iter().map(|t| (t.name.clone(), 1)).collect();
        let r = resolve(&xml, &MaterialShaderInput { variation: None, parameters: &[], custom_maps: &custom, alpha_blending: true });
        for refraction in [None, Some([0.1f32.to_bits(), 1f32.to_bits()])] {
            let maps = MaterialInput { albedo: true, normal: true, gloss: true, emissive: false, refraction };
            let p = compile(&xml, &r, maps, &reader(&base, &path)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(p.scene, refraction.is_some(), "{name}");
            hlsl(&crate::gsl::mesh_source(true, std::slice::from_ref(&p), false));
        }
    }
}
