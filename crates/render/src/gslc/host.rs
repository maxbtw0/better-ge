//! Engine-Tabelle der GSL-Übersetzung: Werte, Funktionen und Texturen, die der GIANTS-Engine-Code bereitstellt und die
//! nicht in `shaders/base.gsl` ausgeschrieben sind. Ein neuer Eintrag steht allen Shadern zur Verfügung.
use super::emit::{coerce, Host, Sc, TexKind, Ty, BOOL, E, F1, F2, F3, F4};
use assets::shader_xml::{ResolvedShader, ShaderXml};

/// Größte Zahl an Custom-Maps je Material (`Material.gsl_maps`).
pub const MAX_MAPS: usize = 16;

const I1: Ty = Ty::Num(Sc::I, 1);
const ENGINE_MAPS: [(&str, &str); 4] =
    [("baseMap", "ALBEDO_MAP_TYPE"), ("normalMap", "NORMAL_MAP_TYPE"), ("glossMap", "GLOSS_MAP_TYPE"), ("emissiveMap", "EMISSIVE_MAP_TYPE")];

/// Globale Werte: GSL-Name, WGSL-Ausdruck, Typ.
///
/// `cShared0` Windstärke, `cShared1/2` Windrichtung (XZ), `cShared3` Jahreszeit (0–4, 0,5 = Juli), `cShared4` Schnee,
/// `cShared5` = `cWetness` Nässe. Die Bedeutung steht in `sharedFunctions.gsl`.
const GLOBALS: [(&str, &str, Ty); 19] = [
    ("cTime_s", "gsl_time()", F1),
    ("cPrevTime_s", "gsl_time()", F1),
    ("cShared0", "cam.weather.x", F1),
    ("cShared1", "cam.wind.x", F1),
    ("cShared2", "cam.wind.y", F1),
    ("cShared3", "cam.env.z", F1),
    ("cShared4", "cam.weather.y", F1),
    ("cShared5", "cam.weather.z", F1),
    ("cWetness", "cam.weather.z", F1),
    ("viewMatrix", "gsl_view()", Ty::Mat(3, 4)),
    ("invViewMatrix", "gsl_inv_view()", Ty::Mat(3, 4)),
    ("projMatrix", "gsl_proj()", Ty::Mat(4, 4)),
    ("viewProjMatrix", "gsl_view_proj()", Ty::Mat(4, 4)),
    ("viewportSize", "gsl_viewport()", F2),
    ("lodViewpoint", "(cam.view_pos.xyz - cam.position.xyz)", F3),
    ("cameraPositionInAbsoluteWorldspace", "cam.position.xyz", F3),
    // Anheben von Decals über das Feldboden-Relief, im Editor nicht nötig
    ("decalTerrainDetailOverlayFakeY", "0.0", F1),
    ("FLT_MAX", "3.4e38", F1),
    ("M_PI", "3.14159265", F1),
];

/// Funktionen von `gsl_host.wgsl` für den Basisshader: GSL-Name, WGSL-Name, Parameter, Ergebnis.
const FUNCTIONS: [(&str, &str, &[Ty], Ty); 28] = [
    ("bgSkyReflection", "gsl_sky_reflection", &[F3, F3], F3),
    ("convertDepthToEyeZ", "gsl_eye_z", &[F1], F1),
    ("bgNormalize", "gsl_normalize", &[F3], F3),
    ("bgProject", "gsl_project", &[F3], F4),
    ("bgFresnel", "gsl_fresnel_spec", &[F3, F1, F1], F3),
    ("bgEnvBrdf", "env_brdf", &[F3, F1, F1], F3),
    ("bgSpecular", "gsl_specular", &[F3, F1, F1, F1, F1, F1, F1], F3),
    ("bgSurface", "gsl_surface", &[F3, F3, F3, F3, F1, F1, F1, F1, F1, F1, F3, F3], Ty::Void),
    ("bgSurfaceDiffuse", "gsl_surface_diffuse", &[], F3),
    ("bgSurfaceSpecular", "gsl_surface_specular", &[], F3),
    ("bgLightCount", "gsl_light_count", &[], I1),
    ("bgLightDirection", "gsl_light_direction", &[I1, F3], F4),
    ("bgLightColor", "gsl_light_color", &[I1], F3),
    ("bgLightFlags", "gsl_light_flags", &[I1], F2),
    ("bgClearCoat", "gsl_coat", &[F3], F3),
    ("bgLighting", "gsl_lighting", &[F3], F3),
    ("bgAmbientDiffuse", "gsl_ambient_diffuse", &[F1], F3),
    ("bgAmbientSpecular", "gsl_ambient_specular", &[F1], F3),
    ("bgFog", "gsl_fog", &[F3, F3, F1], F3),
    ("bgDebugValues", "gsl_debug_values", &[F3, F1, F1, F1], Ty::Void),
    ("bgDebugExtra", "gsl_debug_extra", &[F1, F1, F1, F1, F1, F1], Ty::Void),
    ("bgDebugCustom", "gsl_debug_custom", &[I1], BOOL),
    ("bgMaterialColor", "gsl_material_color", &[], F4),
    ("bgMaterialSpecular", "gsl_material_specular", &[], F3),
    ("bgNormalMaps", "gsl_normal_maps", &[], BOOL),
    ("bgFlipNormal", "gsl_flip_normal", &[BOOL], BOOL),
    ("bgAlphaTested", "gsl_alpha_tested", &[], BOOL),
    ("bgAlphaTest", "gsl_alpha_test", &[F1], Ty::Void),
];

/// Abfragen des Terrains im Pixel-Shader: GSL-Name, WGSL-Name, Ergebnis.
const TERRAIN: [(&str, &str, Ty); 6] = [
    ("getTerrainWorldspaceNormal", "gsl_terrain_normal", F3),
    ("getTerrainDiffuse", "gsl_terrain_diffuse", F3),
    ("getTerrainRoughness", "gsl_terrain_rough", F1),
    ("getTerrainPorosity", "gsl_terrain_porosity", F1),
    ("getTerrainHeightAbsolute", "gsl_terrain_height", F1),
    ("getHeightAboveTerrain", "gsl_terrain_above", F1),
];

pub struct Engine<'a> {
    pub resolved: &'a ResolvedShader,
    pub xml: &'a ShaderXml,
    /// Defines `*_MAP_TYPE`: Material-Texturen, die der Shader als Array anspricht.
    pub arrays: Vec<String>,
    /// Belegte Custom-Map-Slots (Name), Reihenfolge = `gsl_maps`.
    pub maps: Vec<String>,
    /// Vereinfachungen, die der Nutzer kennen sollte.
    pub notes: Vec<String>,
    /// Fragt das Terrain unter der Fläche ab.
    pub terrain: bool,
    /// Liest die Szene hinter der Fläche.
    pub scene: bool,
}

impl Engine<'_> {
    fn note(&mut self, text: String) {
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    fn texture(&mut self, name: &str) -> Option<Result<E, String>> {
        if let Some(k) = ENGINE_MAPS.iter().position(|m| m.0 == name) {
            let kind = if self.arrays.iter().any(|a| a == ENGINE_MAPS[k].1) { TexKind::Array } else { TexKind::D2 };
            return Some(Ok(E::new(format!("{k}u"), Ty::Tex(kind))));
        }
        if name == "refractionMap" {
            return Some(Ok(E::new("SCENE", Ty::Tex(TexKind::D2))));
        }
        let t = self.xml.texture(name)?;
        let kind = match t.kind.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None | Some("2d") => TexKind::D2,
            Some("2darray") => TexKind::Array,
            Some(k) => return Some(Err(t!("Texture {name}: type {k} not supported"))),
        };
        let Some(m) = self.resolved.map(name) else {
            return Some(Err(t!("Texture {name} is not active in this variation")));
        };
        if m.file_id.is_none() && m.default_filename.is_none() {
            // Ohne Custommap und ohne defaultFilename ist die Textur ungebunden (liefert 0).
            return Some(Ok(E::new(format!("MISSING:{name}"), Ty::Tex(kind))));
        }
        let slot = match self.maps.iter().position(|m| m == name) {
            Some(i) => i,
            None if self.maps.len() >= MAX_MAPS => return Some(Err(t!("More than {MAX_MAPS} custom maps"))),
            None => {
                self.maps.push(name.to_string());
                self.maps.len() - 1
            }
        };
        Some(Ok(E::new(format!("{}u", 4 + slot), Ty::Tex(kind))))
    }

    /// Texturzugriffe. Argumente nach der Textur: Sampler, UV, danach je nach Funktion Ebene, Mip-Stufe, Ableitungen.
    fn sample(&mut self, name: &str, a: &[E], vertex: bool) -> Result<Option<E>, String> {
        let Some(Ty::Tex(kind)) = a.first().map(|t| t.ty.clone()) else { return Ok(None) };
        let k = a[0].s.clone();
        if let Some(tex) = k.strip_prefix("MISSING:") {
            // Ungebundene Textur: im Pixel-Shader 0 (wie GIANTS), im Vertex-Shader nicht darstellbar (z. B. `trackArray`
            // ohne Datei: alle Glieder fielen in den Ursprung), dann Standardvorschau.
            return if vertex {
                Err(t!("Texture {tex} without a file in the vertex shader"))
            } else if matches!(name, "tex2DSize" | "tex2DGetNumMipLevels") {
                Ok(Some(E::new("vec2u(1u)", Ty::Num(Sc::U, 2))))
            } else {
                Ok(Some(E::new("vec4f(0.0)", F4)))
            };
        }
        if k == "SCENE" {
            if vertex {
                return Err(t!("Scene behind the surface in the vertex shader").into());
            }
            self.scene = true;
            let uv = coerce(a.get(2).ok_or(t!("Texture coordinate missing"))?.clone(), &F2)?.s;
            return Ok(Some(E::new(format!("gsl_scene({uv})"), F4)));
        }
        let float = |e: &E| coerce(e.clone(), &F1).map(|e| e.s);
        match name {
            "tex2DSize" => return Ok(Some(E::new(format!("gsl_tex_size({k}, {})", kind == TexKind::Array), Ty::Num(Sc::U, 2)))),
            "tex2DGetNumMipLevels" => return Ok(Some(E::new(format!("gsl_tex_mips({k})"), Ty::Num(Sc::U, 1)))),
            "tex2DFetch" => {
                let p = coerce(a.get(1).ok_or(t!("Position missing"))?.clone(), &Ty::Num(Sc::I, 2))?.s;
                return Ok(Some(E::new(
                    match kind {
                        TexKind::Array => format!("gsl_fetch_array({k}, {p}, {})", coerce(a.get(2).ok_or(t!("Layer missing##texture"))?.clone(), &I1)?.s),
                        TexKind::D2 => format!("gsl_fetch({k}, {p})"),
                    },
                    F4,
                )));
            }
            _ => {}
        }
        // `tex2D(map, uv)` ohne Sampler ist die alte Schreibweise.
        let (sampler, uv, rest) = if name == "tex2D" {
            ("wrap", a.get(1), a.get(2..).unwrap_or_default())
        } else {
            (a.get(1).map_or("wrap", |s| s.s.as_str()), a.get(2), a.get(3..).unwrap_or_default())
        };
        let uv = coerce(uv.ok_or(t!("Texture coordinate missing"))?.clone(), &F2)?.s;
        let uv = match sampler {
            "clamp" | "point" => format!("gsl_clamp_uv({k}, {uv}, {})", sampler == "point"),
            _ => uv,
        };
        // Zusatzargumente der Funktion (Mip-Stufe bzw. zwei Ableitungen); davor steht optional die Ebene. GSL nimmt sie
        // auch bei einfachen Texturen an (`tex2DSample(mParallaxMap, s, uv, layer)`).
        let extra = match name {
            "tex2D" | "tex2DSample" => 0,
            "tex2DSampleLod" => 1,
            "tex2DSampleGrad" => 2,
            _ => return Ok(None),
        };
        if rest.len() < extra || rest.len() > extra + 1 {
            return Err(t!("{} arguments", a.len()));
        }
        let (layer, extra) = rest.split_at(rest.len() - extra);
        if kind == TexKind::Array && vertex {
            let layer = float(layer.first().ok_or(t!("Layer missing##texture"))?)?;
            let lod = extra.first().map_or(Ok("0.0".into()), float)?;
            return Ok(Some(E::new(format!("gsl_sample_array_level({k}, {uv}, {layer}, {lod})"), F4)));
        }
        if kind == TexKind::Array {
            let layer = float(layer.first().ok_or(t!("Layer missing##texture"))?)?;
            return Ok(Some(E::new(
                match extra {
                    [] => format!("gsl_sample_layer({k}, {uv}, {layer})"),
                    [lod] => format!("gsl_sample_array_level({k}, {uv}, {layer}, {})", float(lod)?),
                    [dx, dy, ..] => {
                        let d = |e: &E| coerce(e.clone(), &F2).map(|e| e.s);
                        format!("gsl_sample_layer_grad({k}, {uv}, {layer}, {}, {})", d(dx)?, d(dy)?)
                    }
                },
                F4,
            )));
        }
        let e = match extra {
            [] if vertex => format!("gsl_sample_level({k}, {uv}, 0.0)"),
            [] => format!("gsl_sample({k}, {uv})"),
            [lod] => format!("gsl_sample_level({k}, {uv}, {})", float(lod)?),
            [dx, dy, ..] => {
                let d = |e: &E| coerce(e.clone(), &F2).map(|e| e.s);
                format!("gsl_sample_grad({k}, {uv}, {}, {})", d(dx)?, d(dy)?)
            }
        };
        Ok(Some(E::new(e, F4)))
    }
}

impl Host for Engine<'_> {
    fn global(&mut self, name: &str) -> Option<Result<E, String>> {
        if let Some((_, s, t)) = GLOBALS.iter().find(|g| g.0 == name) {
            return Some(Ok(E::new(*s, t.clone())));
        }
        if let Some(t) = self.texture(name) {
            return Some(t);
        }
        // Engine-Sampler: `standardMaterialSampler`, `samplerBilinearClamp`, `samplerPointWrap`, …
        let low = name.to_ascii_lowercase();
        (low.starts_with("sampler") || low.ends_with("sampler")).then(|| {
            let kind = if low.contains("point") {
                "point"
            } else if low.contains("clamp") {
                "clamp"
            } else {
                "wrap"
            };
            Ok(E::new(kind, Ty::Sampler))
        })
    }

    fn call(&mut self, name: &str, args: &[E], vertex: bool) -> Option<Result<E, String>> {
        if name == "bgSkyReflection" {
            self.note(t!("Reflection shows only the sky").into());
        }
        if let Some((_, wgsl, params, ret)) = FUNCTIONS.iter().find(|f| f.0 == name && f.2.len() == args.len()) {
            let args: Result<Vec<String>, String> = args.iter().zip(*params).map(|(a, t)| coerce(a.clone(), t).map(|e| e.s)).collect();
            return Some(args.map(|a| E::new(format!("{wgsl}({})", a.join(", ")), ret.clone())).map_err(|e| format!("{name}: {e}")));
        }
        if let Some((_, wgsl, ty)) = TERRAIN.iter().find(|t| t.0 == name).filter(|_| !vertex) {
            // Position relativ zur Kamera; ohne sie gilt die der Fläche. Letztes Argument der Höhen: Anteil des Displacements.
            let at = args.iter().find(|a| a.ty == F3).map_or("gsl_world".into(), |a| a.s.clone());
            let displaced = match args.last().filter(|_| *ty == F1 && name.contains("Height")) {
                Some(a) => match coerce(a.clone(), &F1) {
                    Ok(e) => format!(", {}", e.s),
                    Err(e) => return Some(Err(format!("{name}: {e}"))),
                },
                None => String::new(),
            };
            self.terrain = true;
            return Some(Ok(E::new(format!("{wgsl}({at}{displaced})"), ty.clone())));
        }
        if name == "getLinearSceneDepth" {
            // Tiefe der Szene hinter durchsichtigen Flächen: gilt als unendlich weit weg.
            self.note(t!("Soft transition to the geometry behind (scene depth)").into());
            return Some(Ok(E::new("1e9", F1)));
        }
        if !name.starts_with("tex2D") {
            return None;
        }
        self.sample(name, args, vertex).map_err(|e| format!("{name}: {e}")).transpose()
    }
}
