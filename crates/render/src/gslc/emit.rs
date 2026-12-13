//! Typisierte Übersetzung von GSL-Anweisungen und -Funktionen nach WGSL.
//!
//! GSL folgt HLSL: implizite Skalar-/Vektorumwandlungen, Swizzle-Zuweisungen, `?:` und Matrizen in Zeilenform.
//! Der Übersetzer bildet diese Regeln explizit in WGSL nach. Engine-Bezeichner (Strukturen, Texturen,
//! Engine-Funktionen) stellt [`Host`] bereit.
use super::syntax::{Expr, Func, Stmt};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sc {
    B,
    I,
    U,
    F,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Void,
    /// Skalar (`n = 1`) oder Vektor.
    Num(Sc, u8),
    /// Quadratische Matrix (2–4).
    Mat(u8),
    Struct(String),
    Array(Box<Ty>, u32),
    /// Textur der Engine bzw. der Shader-XML (`array`: `texture2DArray`).
    Tex { array: bool },
    Sampler,
}

pub const F1: Ty = Ty::Num(Sc::F, 1);
pub const F2: Ty = Ty::Num(Sc::F, 2);
pub const F3: Ty = Ty::Num(Sc::F, 3);
pub const F4: Ty = Ty::Num(Sc::F, 4);

impl Ty {
    pub fn wgsl(&self) -> String {
        match self {
            Ty::Void => "void".into(),
            Ty::Num(s, 1) => match s {
                Sc::B => "bool",
                Sc::I => "i32",
                Sc::U => "u32",
                Sc::F => "f32",
            }
            .into(),
            Ty::Num(s, n) => match s {
                Sc::B => format!("vec{n}<bool>"),
                Sc::I => format!("vec{n}i"),
                Sc::U => format!("vec{n}u"),
                Sc::F => format!("vec{n}f"),
            },
            Ty::Mat(n) => format!("mat{n}x{n}f"),
            Ty::Struct(s) => s.clone(),
            Ty::Array(t, n) => format!("array<{}, {n}>", t.wgsl()),
            Ty::Tex { .. } | Ty::Sampler => "u32".into(),
        }
    }

    fn scalar(&self) -> Option<Sc> {
        match self {
            Ty::Num(s, _) => Some(*s),
            _ => None,
        }
    }

    fn dim(&self) -> u8 {
        match self {
            Ty::Num(_, n) => *n,
            _ => 0,
        }
    }
}

/// GSL-Typname → Typ (Engine-Strukturen über [`Host::struct_name`]).
pub fn parse_type(name: &str, host: &dyn Host) -> Result<Ty, String> {
    let base = name.split('<').next().unwrap_or(name);
    Ok(match base {
        "void" => Ty::Void,
        "bool" => Ty::Num(Sc::B, 1),
        "int" => Ty::Num(Sc::I, 1),
        "uint" => Ty::Num(Sc::U, 1),
        "float" | "half" | "float1" => F1,
        "float2" | "half2" => F2,
        "float3" | "half3" => F3,
        "float4" | "half4" => F4,
        "int2" => Ty::Num(Sc::I, 2),
        "int3" => Ty::Num(Sc::I, 3),
        "int4" => Ty::Num(Sc::I, 4),
        "uint2" => Ty::Num(Sc::U, 2),
        "uint3" => Ty::Num(Sc::U, 3),
        "uint4" => Ty::Num(Sc::U, 4),
        "bool2" => Ty::Num(Sc::B, 2),
        "bool3" => Ty::Num(Sc::B, 3),
        "bool4" => Ty::Num(Sc::B, 4),
        "float2x2" => Ty::Mat(2),
        "float3x3" => Ty::Mat(3),
        "float4x4" => Ty::Mat(4),
        "texture2D" => Ty::Tex { array: false },
        "texture2DArray" => Ty::Tex { array: true },
        "sampler" | "SamplerState" => Ty::Sampler,
        _ => return host.struct_name(base).map(Ty::Struct).ok_or_else(|| format!("Typ {name} nicht unterstützt")),
    })
}

/// Übersetzter Ausdruck.
#[derive(Clone, Debug)]
pub struct E {
    pub s: String,
    pub ty: Ty,
    /// Ganzzahl-Literal ohne Suffix (passt sich wie in HLSL dem anderen Operanden an).
    pub lit: bool,
}

impl E {
    pub fn new(s: impl Into<String>, ty: Ty) -> E {
        E { s: s.into(), ty, lit: false }
    }
}

/// Engine-Anbindung: Strukturen, Variablen und Funktionen, die nicht aus der XML stammen.
pub trait Host {
    /// WGSL-Strukturname zu einem GSL-Engine-Typ (`VS_INPUT`, `ObjectParameters`, …).
    fn struct_name(&self, gsl: &str) -> Option<String>;
    /// Felder einer WGSL-Struktur (GSL-Name, WGSL-Zugriff, Typ).
    fn field(&self, strukt: &str, name: &str) -> Option<(String, Ty)>;
    /// Globale Engine-Variable (`cTime_s`) oder Textur/Sampler.
    fn global(&mut self, name: &str) -> Option<Result<E, String>>;
    /// Engine-Funktion (`getDefaultTexCoords`, Texturzugriffe, …); `None` = nicht zuständig.
    fn call(&mut self, name: &str, args: &[E], vertex: bool) -> Option<Result<E, String>>;
    /// Stufe, für die übersetzt wird (Strukturen können je Stufe verschieden sein).
    fn set_stage(&mut self, _vertex: bool) {}
}

#[derive(Clone, Debug)]
struct Var {
    wgsl: String,
    ty: Ty,
}

/// Gültigkeitsbereiche einer Funktion.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    levels: Vec<HashMap<String, Var>>,
}

impl Scope {
    pub fn new() -> Scope {
        Scope { levels: vec![HashMap::new()] }
    }

    /// Variable unter GSL-Namen `name` (WGSL `wgsl`) bekannt machen.
    pub fn define(&mut self, name: &str, wgsl: impl Into<String>, ty: Ty) {
        self.levels.last_mut().unwrap().insert(name.to_string(), Var { wgsl: wgsl.into(), ty });
    }

    fn get(&self, name: &str) -> Option<&Var> {
        self.levels.iter().rev().find_map(|l| l.get(name))
    }

    fn push(&mut self) {
        self.levels.push(HashMap::new());
    }

    fn pop(&mut self) {
        self.levels.pop();
    }
}

/// Bibliotheksfunktion (aus Include oder Injektion), wird erst bei Bedarf übersetzt.
pub struct LibFunc {
    pub func: Result<Func, String>,
    /// Nur im Vertex- bzw. Pixel-Shader verfügbar (`LIB_FUNCTION_VS`/`_FS`).
    pub vertex: Option<bool>,
}

pub struct Emitter<'h> {
    pub host: &'h mut dyn Host,
    pub lib: HashMap<String, Vec<LibFunc>>,
    /// Übersetzte Funktionen (Name, WGSL) in Abhängigkeitsreihenfolge.
    pub items: Vec<(String, String)>,
    done: HashMap<(String, Vec<Ty>, bool), (String, Ty)>,
    expanding: Vec<String>,
    tmp: usize,
    /// Aktuelle Stufe (Vertex-Shader: keine Ableitungen).
    pub vertex: bool,
}

const SWIZZLE: &str = "xyzwrgba";

fn swizzle_index(c: char) -> Option<usize> {
    SWIZZLE.find(c).map(|i| i % 4)
}

fn is_swizzle(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4 && (s.chars().all(|c| "xyzw".contains(c)) || s.chars().all(|c| "rgba".contains(c)))
}

fn float_lit(text: &str) -> String {
    if text.contains(['.', 'e', 'E']) { text.to_string() } else { format!("{text}.0") }
}

/// Rangfolge der Skalararten für arithmetische Operationen (HLSL: bool < int < uint < float).
fn promote(a: Sc, b: Sc) -> Sc {
    let rank = |s: Sc| match s {
        Sc::B => 0,
        Sc::I => 1,
        Sc::U => 2,
        Sc::F => 3,
    };
    if rank(a) >= rank(b) { a } else { b }
}

impl<'h> Emitter<'h> {
    pub fn new(host: &'h mut dyn Host) -> Self {
        Emitter { host, lib: HashMap::new(), items: Vec::new(), done: HashMap::new(), expanding: Vec::new(), tmp: 0, vertex: false }
    }

    pub fn add_function(&mut self, name: &str, func: Result<Func, String>, vertex: Option<bool>) {
        self.lib.entry(name.to_string()).or_default().push(LibFunc { func, vertex });
    }

    fn temp(&mut self) -> String {
        self.tmp += 1;
        format!("t_{}", self.tmp)
    }

    // ------------------------------------------------------------------ Umwandlungen

    /// Wert `e` in Typ `to` umwandeln (HLSL-Regeln: Splat, Kürzen, Skalarumwandlung).
    pub fn coerce(&self, e: E, to: &Ty) -> Result<E, String> {
        if &e.ty == to && !(e.lit && matches!(to, Ty::Num(Sc::F, _))) {
            return Ok(E { lit: false, ..e });
        }
        let err = || format!("{} kann nicht in {} umgewandelt werden", e.ty.wgsl(), to.wgsl());
        match (&e.ty, to) {
            (Ty::Num(from, n), Ty::Num(sc, m)) => {
                let (from, n, sc, m) = (*from, *n, *sc, *m);
                // Komponenten anpassen
                let mut s = e.s.clone();
                let mut dim = n;
                if n > 1 && m < n {
                    s = format!("({s}).{}", &"xyzw"[..m as usize]);
                    dim = m;
                }
                if n > 1 && m > n {
                    return Err(err());
                }
                // Skalarart anpassen
                let scalar_s = if from == sc {
                    s
                } else if e.lit && dim == 1 {
                    let plain = s.chars().all(|c| c.is_ascii_digit());
                    match (sc, plain) {
                        (Sc::F, true) => float_lit(&s),
                        (Sc::U, true) => format!("{s}u"),
                        (Sc::I, true) => format!("{s}i"),
                        (Sc::F, false) => format!("f32({s})"),
                        (Sc::U, false) => format!("u32({s})"),
                        (Sc::I, false) => format!("i32({s})"),
                        (Sc::B, _) => format!("({s} != 0)"),
                    }
                } else {
                    let target = Ty::Num(sc, dim).wgsl();
                    match (from, sc) {
                        (_, Sc::B) => {
                            let zero = Ty::Num(from, dim).wgsl();
                            format!("({s} != {zero}(0))")
                        }
                        (Sc::B, _) => {
                            let t = Ty::Num(sc, dim).wgsl();
                            format!("select({t}(0), {t}(1), {s})")
                        }
                        _ => format!("{target}({s})"),
                    }
                };
                let out = if dim == 1 && m > 1 { format!("{}({scalar_s})", Ty::Num(sc, m).wgsl()) } else { scalar_s };
                Ok(E::new(out, to.clone()))
            }
            (Ty::Mat(4), Ty::Mat(3)) => Ok(E::new(format!("gsl_mat3({})", e.s), to.clone())),
            _ => Err(err()),
        }
    }

    fn to_bool(&self, e: E) -> Result<E, String> {
        let n = e.ty.dim().max(1);
        self.coerce(e, &Ty::Num(Sc::B, n))
    }

    /// Gemeinsamer Typ zweier Operanden (Skalarart und Dimension), wie HLSL für arithmetische Operatoren.
    fn common(&self, a: &E, b: &E) -> Result<(Sc, u8), String> {
        let (Some(sa), Some(sb)) = (a.ty.scalar(), b.ty.scalar()) else {
            return Err(format!("Operanden {} und {}", a.ty.wgsl(), b.ty.wgsl()));
        };
        let sc = if a.lit && !b.lit {
            sb
        } else if b.lit && !a.lit {
            sa
        } else {
            promote(sa, sb)
        };
        let (na, nb) = (a.ty.dim(), b.ty.dim());
        let n = if na == 1 {
            nb
        } else if nb == 1 {
            na
        } else {
            na.min(nb)
        };
        Ok((sc, n))
    }

    // ------------------------------------------------------------------ Ausdrücke

    pub fn expr(&mut self, scope: &mut Scope, e: &Expr) -> Result<E, String> {
        match e {
            Expr::Num { text, float, unsigned } => Ok(if *float {
                E::new(float_lit(text), F1)
            } else if *unsigned {
                E::new(format!("{text}u"), Ty::Num(Sc::U, 1))
            } else {
                E { s: text.clone(), ty: Ty::Num(Sc::I, 1), lit: true }
            }),
            Expr::Var(name) => {
                if let Some(v) = scope.get(name) {
                    return Ok(E::new(v.wgsl.clone(), v.ty.clone()));
                }
                match name.as_str() {
                    "true" | "false" => return Ok(E::new(name.clone(), Ty::Num(Sc::B, 1))),
                    _ => {}
                }
                self.host.global(name).unwrap_or_else(|| Err(format!("Unbekannter Bezeichner {name}")))
            }
            Expr::Member(base, m) => {
                let b = self.expr(scope, base)?;
                self.member(b, m)
            }
            Expr::Index(base, i) => {
                let b = self.expr(scope, base)?;
                let i = self.expr(scope, i)?;
                let idx = match i.ty {
                    Ty::Num(Sc::U, 1) => i,
                    _ => self.coerce(i, &Ty::Num(Sc::I, 1))?,
                };
                match &b.ty {
                    Ty::Array(t, _) => Ok(E::new(format!("{}[{}]", b.s, idx.s), (**t).clone())),
                    Ty::Num(sc, n) if *n > 1 => Ok(E::new(format!("{}[{}]", b.s, idx.s), Ty::Num(*sc, 1))),
                    // HLSL indiziert Matrizen zeilenweise, WGSL spaltenweise.
                    Ty::Mat(n) => Ok(E::new(format!("transpose({})[{}]", b.s, idx.s), Ty::Num(Sc::F, *n))),
                    t => Err(format!("Index auf {}", t.wgsl())),
                }
            }
            Expr::Cast(ty, inner) => {
                let to = parse_type(ty, &*self.host)?;
                let v = self.expr(scope, inner)?;
                let v = match (&v.ty, &to) {
                    // `(float3)x` mit Skalar = Splat, mit größerem Vektor = Kürzen; beides deckt coerce ab.
                    _ => v,
                };
                self.coerce(v, &to)
            }
            Expr::Unary(op, inner) => {
                let v = self.expr(scope, inner)?;
                match *op {
                    "-" => Ok(E { s: format!("(-{})", v.s), ty: v.ty, lit: v.lit }),
                    "!" => {
                        let b = self.to_bool(v)?;
                        Ok(E::new(format!("(!{})", b.s), b.ty))
                    }
                    "~" => Ok(E::new(format!("(~{})", v.s), v.ty)),
                    _ => Err(format!("Operator {op}")),
                }
            }
            Expr::Binary(op, a, b) => {
                let a = self.expr(scope, a)?;
                let b = self.expr(scope, b)?;
                self.binary(op, a, b)
            }
            Expr::Ternary(c, a, b) => {
                let c = self.expr(scope, c)?;
                let a = self.expr(scope, a)?;
                let b = self.expr(scope, b)?;
                let (sc, n) = self.common(&a, &b)?;
                let t = Ty::Num(sc, n);
                let a = self.coerce(a, &t)?;
                let b = self.coerce(b, &t)?;
                let cd = if c.ty.dim() <= 1 { 1 } else { n };
                let c = self.coerce(c, &Ty::Num(Sc::B, cd))?;
                Ok(E::new(format!("select({}, {}, {})", b.s, a.s, c.s), t))
            }
            Expr::Assign(..) => Err("Zuweisung innerhalb eines Ausdrucks".into()),
            Expr::Call(name, args) => self.call(scope, name, args),
        }
    }

    fn member(&mut self, b: E, m: &str) -> Result<E, String> {
        match &b.ty {
            Ty::Struct(s) => {
                let (access, ty) = self.host.field(s, m).ok_or_else(|| format!("Feld {m} fehlt in {s}"))?;
                Ok(E::new(format!("{}.{access}", b.s), ty))
            }
            Ty::Num(sc, n) if is_swizzle(m) => {
                let sc = *sc;
                if m.chars().any(|c| swizzle_index(c).unwrap() >= *n as usize) {
                    return Err(format!("Swizzle .{m} auf {}", b.ty.wgsl()));
                }
                if *n == 1 {
                    // HLSL erlaubt `x.x` und `x.xxx` auf Skalaren.
                    return Ok(if m.len() == 1 { b } else { E::new(format!("{}({})", Ty::Num(sc, m.len() as u8).wgsl(), b.s), Ty::Num(sc, m.len() as u8)) });
                }
                Ok(E::new(format!("{}.{m}", b.s), Ty::Num(sc, m.len() as u8)))
            }
            t => Err(format!("Zugriff .{m} auf {}", t.wgsl())),
        }
    }

    pub fn binary(&mut self, op: &str, a: E, b: E) -> Result<E, String> {
        match op {
            "&&" | "||" => {
                let a = self.coerce(a, &Ty::Num(Sc::B, 1))?;
                let b = self.coerce(b, &Ty::Num(Sc::B, 1))?;
                Ok(E::new(format!("({} {op} {})", a.s, b.s), Ty::Num(Sc::B, 1)))
            }
            "<<" | ">>" => {
                let sa = a.ty.scalar().ok_or("Shift")?;
                let sa = if sa == Sc::F || sa == Sc::B { return Err("Shift auf float".into()) } else { sa };
                let n = a.ty.dim();
                let target = Ty::Num(if a.lit { Sc::U } else { sa }, n);
                let a = self.coerce(a, &target)?;
                let b = self.coerce(b, &Ty::Num(Sc::U, n))?;
                let ty = a.ty.clone();
                Ok(E::new(format!("({} {op} {})", a.s, b.s), ty))
            }
            "*" if matches!(a.ty, Ty::Mat(_)) || matches!(b.ty, Ty::Mat(_)) => {
                if matches!((&a.ty, &b.ty), (Ty::Mat(_), Ty::Num(_, 1)) | (Ty::Num(_, 1), Ty::Mat(_))) {
                    let (m, s) = if matches!(a.ty, Ty::Mat(_)) { (a, b) } else { (b, a) };
                    let s = self.coerce(s, &F1)?;
                    let ty = m.ty.clone();
                    return Ok(E::new(format!("({} * {})", m.s, s.s), ty));
                }
                Err("Komponentenweise Matrixmultiplikation (*) nicht unterstützt".into())
            }
            _ => {
                let (sc, n) = self.common(&a, &b)?;
                let cmp = matches!(op, "<" | ">" | "<=" | ">=" | "==" | "!=");
                let bitwise = matches!(op, "&" | "|" | "^");
                if bitwise && sc == Sc::F {
                    return Err(format!("Operator {op} auf float"));
                }
                let lit = a.lit && b.lit;
                // Skalar mit Vektor ist in WGSL für Arithmetik erlaubt, nicht für Vergleiche/Bitoperationen.
                let ta = if a.ty.dim() == 1 && !cmp && !bitwise { Ty::Num(sc, 1) } else { Ty::Num(sc, n) };
                let tb = if b.ty.dim() == 1 && !cmp && !bitwise { Ty::Num(sc, 1) } else { Ty::Num(sc, n) };
                let (ca, cb) = if lit { (a, b) } else { (self.coerce(a, &ta)?, self.coerce(b, &tb)?) };
                let ty = if cmp { Ty::Num(Sc::B, n) } else { Ty::Num(sc, n) };
                Ok(E { s: format!("({} {op} {})", ca.s, cb.s), ty: if lit && !cmp { Ty::Num(Sc::I, 1) } else { ty }, lit: lit && !cmp })
            }
        }
    }

    // ------------------------------------------------------------------ Aufrufe

    fn call(&mut self, scope: &mut Scope, name: &str, args: &[Expr]) -> Result<E, String> {
        let mut a = Vec::with_capacity(args.len());
        for x in args {
            a.push(self.expr(scope, x)?);
        }
        if super::syntax::is_type(name) {
            return self.construct(name, a);
        }
        if let Some(r) = self.intrinsic(name, &a)? {
            return Ok(r);
        }
        let vertex = self.vertex;
        if let Some(r) = self.host.call(name, &a, vertex) {
            return r;
        }
        self.user_call(name, a)
    }

    fn construct(&mut self, name: &str, a: Vec<E>) -> Result<E, String> {
        let ty = parse_type(name, &*self.host)?;
        match &ty {
            Ty::Num(sc, n) => {
                if a.len() == 1 {
                    return self.coerce(a.into_iter().next().unwrap(), &ty);
                }
                let mut parts = Vec::new();
                let mut count = 0;
                for x in a {
                    let d = x.ty.dim();
                    count += d;
                    parts.push(self.coerce(x, &Ty::Num(*sc, d))?.s);
                }
                if count != *n {
                    return Err(format!("{name} mit {count} Komponenten"));
                }
                Ok(E::new(format!("{}({})", ty.wgsl(), parts.join(", ")), ty))
            }
            Ty::Mat(n) => {
                let n = *n;
                // HLSL übergibt Zeilen, WGSL erwartet Spalten.
                let parts: Vec<String> = if a.len() == (n * n) as usize {
                    a.into_iter().map(|x| self.coerce(x, &F1).map(|e| e.s)).collect::<Result<_, _>>()?
                } else if a.len() == n as usize {
                    a.into_iter().map(|x| self.coerce(x, &Ty::Num(Sc::F, n)).map(|e| e.s)).collect::<Result<_, _>>()?
                } else if a.len() == 1 {
                    return self.coerce(a.into_iter().next().unwrap(), &ty);
                } else {
                    return Err(format!("{name} mit {} Argumenten", a.len()));
                };
                Ok(E::new(format!("transpose({}({}))", ty.wgsl(), parts.join(", ")), ty))
            }
            _ => Err(format!("Konstruktor {name}")),
        }
    }

    /// Eingebaute HLSL-Funktionen.
    fn intrinsic(&mut self, name: &str, a: &[E]) -> Result<Option<E>, String> {
        let unify = |em: &Self, args: &[E], min_dim: u8| -> Result<(Vec<String>, Ty), String> {
            let mut sc = Sc::F;
            let mut n = min_dim;
            let mut all_int = true;
            for x in args {
                let s = x.ty.scalar().ok_or_else(|| format!("{name}: Argument {}", x.ty.wgsl()))?;
                if !x.lit {
                    all_int &= s != Sc::F;
                }
                n = n.max(x.ty.dim());
            }
            if all_int && args.iter().any(|x| !x.lit) {
                sc = args.iter().filter(|x| !x.lit).map(|x| x.ty.scalar().unwrap()).fold(Sc::I, promote);
                if sc == Sc::B {
                    sc = Sc::I;
                }
            }
            let ty = Ty::Num(sc, n);
            let s = args.iter().map(|x| em.coerce(x.clone(), &ty).map(|e| e.s)).collect::<Result<Vec<_>, _>>()?;
            Ok((s, ty))
        };
        let float_fn = |w: &str, args: &[E], em: &Self| -> Result<E, String> {
            let n = args.iter().map(|x| x.ty.dim()).max().unwrap_or(1);
            let ty = Ty::Num(Sc::F, n);
            let s = args.iter().map(|x| em.coerce(x.clone(), &ty).map(|e| e.s)).collect::<Result<Vec<_>, _>>()?;
            Ok(E::new(format!("{w}({})", s.join(", ")), ty))
        };
        let r = match (name, a.len()) {
            ("abs" | "min" | "max" | "clamp" | "sign", _) => {
                let (s, ty) = unify(self, a, 1)?;
                let w = if name == "sign" && ty.scalar() != Some(Sc::F) { "sign" } else { name };
                E::new(format!("{w}({})", s.join(", ")), if name == "sign" { Ty::Num(Sc::F, ty.dim()) } else { ty })
            }
            ("floor" | "ceil" | "round" | "trunc" | "sqrt" | "exp" | "exp2" | "log" | "log2" | "sin" | "cos" | "tan" | "asin"
            | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "saturate" | "normalize" | "radians" | "degrees" | "pow"
            | "step" | "smoothstep" | "atan2" | "reflect" | "fwidth" | "ldexp", _) => {
                if self.vertex && name == "fwidth" {
                    return Err("fwidth im Vertex-Shader".into());
                }
                float_fn(name, a, self)?
            }
            ("frac", 1) => float_fn("fract", a, self)?,
            ("rsqrt", 1) => float_fn("inverseSqrt", a, self)?,
            ("ddx" | "ddy", 1) => {
                if self.vertex {
                    return Err(format!("{name} im Vertex-Shader"));
                }
                float_fn(if name == "ddx" { "dpdx" } else { "dpdy" }, a, self)?
            }
            ("fmod", 2) => {
                // HLSL fmod = Rest mit Vorzeichen des Dividenden, wie WGSL %.
                let n = a[0].ty.dim().max(a[1].ty.dim());
                let ty = Ty::Num(Sc::F, n);
                let x = self.coerce(a[0].clone(), &ty)?;
                let y = self.coerce(a[1].clone(), &ty)?;
                E::new(format!("({} % {})", x.s, y.s), ty)
            }
            ("lerp", 3) => {
                // Der Faktor darf bei Vektoren ein Skalar sein.
                let n = a[0].ty.dim().max(a[1].ty.dim()).max(a[2].ty.dim());
                let ty = Ty::Num(Sc::F, n);
                let x = self.coerce(a[0].clone(), &ty)?;
                let y = self.coerce(a[1].clone(), &ty)?;
                let t = if a[2].ty.dim() == 1 { self.coerce(a[2].clone(), &F1)? } else { self.coerce(a[2].clone(), &ty)? };
                E::new(format!("mix({}, {}, {})", x.s, y.s, t.s), ty)
            }
            ("dot", 2) => {
                let n = a[0].ty.dim().max(a[1].ty.dim());
                let ty = Ty::Num(Sc::F, n);
                let x = self.coerce(a[0].clone(), &ty)?;
                let y = self.coerce(a[1].clone(), &ty)?;
                E::new(format!("dot({}, {})", x.s, y.s), F1)
            }
            ("cross", 2) => {
                let x = self.coerce(a[0].clone(), &F3)?;
                let y = self.coerce(a[1].clone(), &F3)?;
                E::new(format!("cross({}, {})", x.s, y.s), F3)
            }
            ("length", 1) => {
                let x = self.coerce(a[0].clone(), &Ty::Num(Sc::F, a[0].ty.dim()))?;
                E::new(format!("length({})", x.s), F1)
            }
            ("distance", 2) => {
                let n = a[0].ty.dim().max(a[1].ty.dim());
                let ty = Ty::Num(Sc::F, n);
                let x = self.coerce(a[0].clone(), &ty)?;
                let y = self.coerce(a[1].clone(), &ty)?;
                E::new(format!("distance({}, {})", x.s, y.s), F1)
            }
            ("transpose", 1) => E::new(format!("transpose({})", a[0].s), a[0].ty.clone()),
            ("determinant", 1) => E::new(format!("determinant({})", a[0].s), F1),
            ("any" | "all", 1) => {
                let b = self.to_bool(a[0].clone())?;
                if b.ty.dim() == 1 { b } else { E::new(format!("{name}({})", b.s), Ty::Num(Sc::B, 1)) }
            }
            ("mul", 2) => self.mul(a[0].clone(), a[1].clone())?,
            ("isnan" | "isinf", _) => return Err(format!("{name} nicht unterstützt")),
            _ => return Ok(None),
        };
        Ok(Some(r))
    }

    /// `mul(a, b)`: Matrixprodukt. Die Matrizen haben in WGSL dieselbe mathematische Bedeutung wie in GSL.
    fn mul(&mut self, a: E, b: E) -> Result<E, String> {
        match (&a.ty, &b.ty) {
            (Ty::Mat(n), Ty::Num(_, _)) => {
                let n = *n;
                let v = self.coerce(b, &Ty::Num(Sc::F, n))?;
                Ok(E::new(format!("({} * {})", a.s, v.s), Ty::Num(Sc::F, n)))
            }
            (Ty::Num(_, _), Ty::Mat(n)) => {
                let n = *n;
                let v = self.coerce(a, &Ty::Num(Sc::F, n))?;
                Ok(E::new(format!("({} * {})", v.s, b.s), Ty::Num(Sc::F, n)))
            }
            (Ty::Mat(n), Ty::Mat(m)) if n == m => Ok(E::new(format!("({} * {})", a.s, b.s), a.ty.clone())),
            _ => {
                let e = self.binary("*", a, b)?;
                Ok(e)
            }
        }
    }

    fn user_call(&mut self, name: &str, args: Vec<E>) -> Result<E, String> {
        let vertex = self.vertex;
        let Some(cands) = self.lib.get(name) else {
            return Err(format!("Unbekannte Funktion {name}"));
        };
        let mut first_err = None;
        let mut chosen = None;
        for (i, c) in cands.iter().enumerate() {
            if c.vertex.is_some_and(|v| v != vertex) {
                continue;
            }
            match &c.func {
                Ok(f) if f.params.len() == args.len() => {
                    chosen = Some(i);
                    break;
                }
                Ok(_) => {}
                Err(e) => {
                    first_err.get_or_insert_with(|| format!("{name}: {e}"));
                }
            }
        }
        let Some(i) = chosen else {
            return Err(first_err.unwrap_or_else(|| format!("Keine passende Überladung von {name}")));
        };
        let func = self.lib[name][i].func.clone().unwrap();
        let mut params = Vec::new();
        for p in &func.params {
            if p.out {
                return Err(format!("{name}: out-Parameter nicht unterstützt"));
            }
            params.push(parse_type(&p.ty, &*self.host)?);
        }
        let mut call_args = Vec::new();
        for (x, t) in args.into_iter().zip(&params) {
            match t {
                Ty::Tex { .. } | Ty::Sampler => return Err(format!("{name}: Textur-Parameter nicht unterstützt")),
                _ => call_args.push(self.coerce(x, t)?.s),
            }
        }
        let key = (name.to_string(), params.clone(), vertex);
        let (wname, ret) = match self.done.get(&key) {
            Some(x) => x.clone(),
            None => self.emit_function(&func, &params, key)?,
        };
        Ok(E::new(format!("{wname}({})", call_args.join(", ")), ret))
    }

    fn emit_function(&mut self, f: &Func, params: &[Ty], key: (String, Vec<Ty>, bool)) -> Result<(String, Ty), String> {
        if self.expanding.contains(&f.name) || self.expanding.len() > 16 {
            return Err(format!("Rekursion in {}", f.name));
        }
        self.expanding.push(f.name.clone());
        let ret = parse_type(&f.ret, &*self.host)?;
        let wname = format!("gf_{}_{}", f.name, self.done.len());
        let mut scope = Scope::new();
        let mut head = Vec::new();
        let mut prologue = String::new();
        for (p, t) in f.params.iter().zip(params) {
            head.push(format!("a_{}: {}", p.name, t.wgsl()));
            prologue += &format!("    var l_{0} = a_{0};\n", p.name);
            scope.define(&p.name, format!("l_{}", p.name), t.clone());
        }
        let body = self.block_body(&mut scope, &f.body, &ret, 1);
        self.expanding.pop();
        let body = body.map_err(|e| format!("{}: {e}", f.name))?;
        let ret_s = if ret == Ty::Void { String::new() } else { format!(" -> {}", ret.wgsl()) };
        // Nicht jeder Zweig endet mit return (GIANTS verlässt sich auf den Compiler); ein Standardwert genügt.
        let tail = if ret == Ty::Void { String::new() } else { format!("    return {}();\n", ret.wgsl()) };
        let text = format!("fn {wname}({}){ret_s} {{\n{prologue}{body}{tail}}}\n", head.join(", "));
        self.items.push((wname.clone(), text));
        self.done.insert(key, (wname.clone(), ret.clone()));
        Ok((wname, ret))
    }

    // ------------------------------------------------------------------ Anweisungen

    /// Anweisungen in einem neuen Gültigkeitsbereich (`depth` = Einrückung).
    pub fn block_body(&mut self, scope: &mut Scope, stmts: &[Stmt], ret: &Ty, depth: usize) -> Result<String, String> {
        scope.push();
        let mut out = String::new();
        for s in stmts {
            match self.stmt(scope, s, ret, depth) {
                Ok(x) => out += &x,
                Err(e) => {
                    scope.pop();
                    return Err(e);
                }
            }
        }
        scope.pop();
        Ok(out)
    }

    fn stmt(&mut self, scope: &mut Scope, s: &Stmt, ret: &Ty, depth: usize) -> Result<String, String> {
        let ind = "    ".repeat(depth);
        Ok(match s {
            Stmt::Empty => String::new(),
            Stmt::Block(b) => format!("{ind}{{\n{}{ind}}}\n", self.block_body(scope, b, ret, depth + 1)?),
            Stmt::Decl { ty, constant, vars } => {
                let t = parse_type(ty, &*self.host)?;
                let mut out = String::new();
                for d in vars {
                    let vt = match d.array {
                        Some(n) => Ty::Array(Box::new(t.clone()), n),
                        None => t.clone(),
                    };
                    let init = match &d.init {
                        Some(e) => {
                            let v = self.expr(scope, e)?;
                            Some(self.coerce(v, &vt)?.s)
                        }
                        None => None,
                    };
                    let w = format!("l_{}", d.name);
                    let kw = if *constant && init.is_some() { "let" } else { "var" };
                    out += &match init {
                        Some(i) => format!("{ind}{kw} {w}: {} = {i};\n", vt.wgsl()),
                        None => format!("{ind}var {w}: {};\n", vt.wgsl()),
                    };
                    scope.define(&d.name, w, vt);
                }
                out
            }
            Stmt::Expr(Expr::Assign(op, lhs, rhs)) => self.assign(scope, op, lhs, rhs, &ind)?,
            Stmt::Expr(Expr::Call(name, args)) if name == "sincos" && args.len() == 3 => {
                let x = self.expr(scope, &args[0])?;
                let s = self.expr(scope, &args[1])?;
                let c = self.expr(scope, &args[2])?;
                let xs = self.coerce(x.clone(), &Ty::Num(Sc::F, s.ty.dim().max(1)))?;
                let xc = self.coerce(x, &Ty::Num(Sc::F, c.ty.dim().max(1)))?;
                format!("{ind}{} = sin({});\n{ind}{} = cos({});\n", s.s, xs.s, c.s, xc.s)
            }
            Stmt::Expr(e) => {
                let v = self.expr(scope, e)?;
                if v.ty == Ty::Void { format!("{ind}{};\n", v.s) } else { format!("{ind}_ = {};\n", v.s) }
            }
            Stmt::If(c, a, b) => {
                let c = self.expr(scope, c)?;
                let c = self.coerce(c, &Ty::Num(Sc::B, 1))?;
                let a = self.branch(scope, a, ret, depth)?;
                let mut out = format!("{ind}if {} {{\n{a}{ind}}}", c.s);
                if let Some(b) = b {
                    let b = self.branch(scope, b, ret, depth)?;
                    out += &format!(" else {{\n{b}{ind}}}");
                }
                out + "\n"
            }
            Stmt::For(init, cond, step, body) => {
                scope.push();
                let r = (|| -> Result<String, String> {
                    let init = match init {
                        Some(s) => self.stmt(scope, s, ret, depth)?,
                        None => String::new(),
                    };
                    let cond = match cond {
                        Some(c) => {
                            let c = self.expr(scope, c)?;
                            self.coerce(c, &Ty::Num(Sc::B, 1))?.s
                        }
                        None => "true".into(),
                    };
                    let step = match step {
                        Some(Expr::Assign(op, l, r)) => self.assign(scope, op, l, r, "")?.trim().trim_end_matches(';').to_string(),
                        Some(_) => return Err("for-Schritt".into()),
                        None => String::new(),
                    };
                    let body = self.branch(scope, body, ret, depth + 1)?;
                    Ok(format!("{ind}{{\n{init}{ind}    for (; {cond}; {step}) {{\n{body}{ind}    }}\n{ind}}}\n"))
                })();
                scope.pop();
                r?
            }
            Stmt::While(c, body) => {
                let c = self.expr(scope, c)?;
                let c = self.coerce(c, &Ty::Num(Sc::B, 1))?;
                let body = self.branch(scope, body, ret, depth)?;
                format!("{ind}while {} {{\n{body}{ind}}}\n", c.s)
            }
            Stmt::Return(v) => match v {
                Some(e) => {
                    let v = self.expr(scope, e)?;
                    format!("{ind}return {};\n", self.coerce(v, ret)?.s)
                }
                None => format!("{ind}return;\n"),
            },
            Stmt::Break => format!("{ind}break;\n"),
            Stmt::Continue => format!("{ind}continue;\n"),
            // FXC erlaubt discard nicht in Funktionen mit Rückgabewert (X3507).
            Stmt::Discard => return Err("discard im Shader-Code nicht unterstützt".into()),
        })
    }

    fn branch(&mut self, scope: &mut Scope, s: &Stmt, ret: &Ty, depth: usize) -> Result<String, String> {
        match s {
            Stmt::Block(b) => self.block_body(scope, b, ret, depth + 1),
            other => {
                scope.push();
                let r = self.stmt(scope, other, ret, depth + 1);
                scope.pop();
                r
            }
        }
    }

    fn assign(&mut self, scope: &mut Scope, op: &str, lhs: &Expr, rhs: &Expr, ind: &str) -> Result<String, String> {
        let r = self.expr(scope, rhs)?;
        // Mehrkomponentiges Swizzle als Ziel: über Einzelkomponenten zuweisen.
        if let Expr::Member(base, m) = lhs {
            let b = self.expr(scope, base)?;
            if let Ty::Num(sc, n) = b.ty {
                if is_swizzle(m) {
                    let len = m.len() as u8;
                    let current = self.member(b.clone(), m)?;
                    let value = if op == "=" { r } else { self.binary(&op[..op.len() - 1], current.clone(), r)? };
                    if n == 1 {
                        let v = self.coerce(value, &b.ty)?;
                        return Ok(format!("{ind}{} = {};\n", b.s, v.s));
                    }
                    let v = self.coerce(value, &Ty::Num(sc, len))?;
                    if len == 1 {
                        return Ok(format!("{ind}{}.{m} = {};\n", b.s, v.s));
                    }
                    let t = self.temp();
                    let mut out = format!("{ind}{{\n{ind}    let {t} = {};\n", v.s);
                    for (i, c) in m.chars().enumerate() {
                        out += &format!("{ind}    {}.{c} = {t}.{};\n", b.s, &"xyzw"[i..i + 1]);
                    }
                    return Ok(out + &format!("{ind}}}\n"));
                }
            }
        }
        let l = self.expr(scope, lhs)?;
        let value = if op == "=" { r } else { self.binary(&op[..op.len() - 1], l.clone(), r)? };
        let v = self.coerce(value, &l.ty)?;
        Ok(format!("{ind}{} = {};\n", l.s, v.s))
    }
}

