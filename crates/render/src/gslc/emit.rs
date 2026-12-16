//! Typisierte Übersetzung von GSL-Anweisungen und -Funktionen nach WGSL.
//!
//! GSL folgt HLSL: implizite Skalar-/Vektorumwandlungen, Swizzle-Zuweisungen, `?:`, Matrizen in Zeilenform, `out`-
//! Parameter und Zuweisungen innerhalb von Ausdrücken. Der Übersetzer bildet diese Regeln explizit in WGSL nach.
//! Engine-Werte, Texturen und Engine-Funktionen stellt [`Host`] bereit, alles andere steht im GSL-Quelltext
//! (Basisshader, CodeInjections, Includes). Eingebaute HLSL-Funktionen: [`super::intrinsics`].
use super::syntax::{numeric, Declarator, Expr, Field, Func, Item, Stmt};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sc {
    B,
    I,
    U,
    F,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexKind {
    D2,
    Array,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Void,
    /// Skalar (`n = 1`) oder Vektor.
    Num(Sc, u8),
    /// Matrix mit Zeilen und Spalten wie in GSL (`float3x4`).
    Mat(u8, u8),
    Struct(String),
    Array(Box<Ty>, u32),
    /// Textur der Engine bzw. der Shader-XML. Der Ausdruck ist die Texturkennung, keine WGSL-Variable.
    Tex(TexKind),
    /// Sampler; der Ausdruck ist seine Art (`wrap`, `clamp`, `point`).
    Sampler,
}

pub const F1: Ty = Ty::Num(Sc::F, 1);
pub const F2: Ty = Ty::Num(Sc::F, 2);
pub const F3: Ty = Ty::Num(Sc::F, 3);
pub const F4: Ty = Ty::Num(Sc::F, 4);
pub const BOOL: Ty = Ty::Num(Sc::B, 1);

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
            // WGSL nennt zuerst die Spalten.
            Ty::Mat(r, c) => format!("mat{c}x{r}f"),
            Ty::Struct(s) => s.clone(),
            Ty::Array(t, n) => format!("array<{}, {n}>", t.wgsl()),
            Ty::Tex(_) => "Textur".into(),
            Ty::Sampler => "Sampler".into(),
        }
    }

    pub fn scalar(&self) -> Option<Sc> {
        match self {
            Ty::Num(s, _) => Some(*s),
            _ => None,
        }
    }

    pub fn dim(&self) -> u8 {
        match self {
            Ty::Num(_, n) => *n,
            _ => 0,
        }
    }

    fn resource(&self) -> bool {
        matches!(self, Ty::Tex(_) | Ty::Sampler)
    }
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

/// Engine-Anbindung: Werte, Texturen und Funktionen, die nicht im GSL-Quelltext stehen.
pub trait Host {
    /// Globale Engine-Variable (`cTime_s`), Textur oder Sampler.
    fn global(&mut self, name: &str) -> Option<Result<E, String>>;
    /// Engine-Funktion (Texturzugriffe, Lichtquellen, …); `None` = nicht zuständig.
    fn call(&mut self, name: &str, args: &[E], vertex: bool) -> Option<Result<E, String>>;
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

    fn define(&mut self, name: &str, wgsl: impl Into<String>, ty: Ty) {
        self.levels.last_mut().unwrap().insert(name.to_string(), Var { wgsl: wgsl.into(), ty });
    }

    fn get(&self, name: &str) -> Option<&Var> {
        self.levels.iter().rev().find_map(|l| l.get(name))
    }
}

/// Funktion aus Basisshader, Include oder Injektion, wird erst bei Bedarf übersetzt.
#[derive(Clone)]
pub(super) struct LibFunc {
    pub(super) func: Result<Func, String>,
    /// Nur im Vertex- bzw. Pixel-Shader verfügbar.
    vertex: Option<bool>,
}

/// Ziel einer Zuweisung.
#[derive(Clone)]
enum Place {
    Whole(String, Ty),
    Swizzle(String, Sc, Vec<usize>),
    /// Zeile einer Matrix (`m[0]`), Index als WGSL-Ausdruck, beteiligte Spalten.
    Row(String, String, Vec<usize>),
}

/// Name, Parametertypen, übergebene Texturen und Sampler, Vertex-Stufe.
type Key = (String, Vec<Ty>, Vec<String>, bool);

pub struct Emitter<'h> {
    pub host: &'h mut dyn Host,
    pub(super) lib: HashMap<String, Vec<LibFunc>>,
    /// Strukturen des Quelltexts. In WGSL heißen sie je Stufe anders und enthalten nur die benutzten Felder.
    structs: HashMap<String, Vec<Field>>,
    globals: HashMap<String, (String, Declarator)>,
    /// Übersetzte Funktionen (Name, WGSL) in Abhängigkeitsreihenfolge.
    pub items: Vec<(String, String)>,
    done: HashMap<Key, (String, Ty)>,
    /// Benutzte Strukturfelder (WGSL-Struktur, GSL-Feld).
    used: BTreeSet<(String, String)>,
    depth: usize,
    /// Anweisungen, die vor der gerade übersetzten stehen müssen (`out`-Parameter, Zuweisungen in Ausdrücken).
    hoist: Vec<String>,
    tmp: usize,
    /// Aktuelle Stufe (Vertex-Shader: keine Ableitungen).
    pub vertex: bool,
    /// `clip`/`discard` im übersetzten Code.
    pub clips: bool,
    /// Einfügepunkt der aktuellen Anweisung, für Meldungen.
    position: Option<String>,
}

const XYZW: &str = "xyzw";

fn comp(i: usize) -> &'static str {
    &XYZW[i..i + 1]
}

fn swizzle(s: &str) -> Option<Vec<usize>> {
    if s.is_empty() || s.len() > 4 {
        return None;
    }
    ["xyzw", "rgba"].iter().find_map(|set| s.chars().map(|c| set.find(c)).collect::<Option<Vec<_>>>())
}

fn float_lit(text: &str) -> String {
    if text.contains(['.', 'e', 'E']) { text.to_string() } else { format!("{text}.0") }
}

fn plain_int(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Rangfolge der Skalararten für arithmetische Operationen (HLSL: bool < int < uint < float).
pub fn promote(a: Sc, b: Sc) -> Sc {
    if a as u8 >= b as u8 { a } else { b }
}

/// Wert `e` in Typ `to` umwandeln (HLSL-Regeln: Splat, Kürzen, Skalarumwandlung).
pub fn coerce(e: E, to: &Ty) -> Result<E, String> {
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
                s = format!("({s}).{}", &XYZW[..m as usize]);
                dim = m;
            }
            if n > 1 && m > n {
                return Err(err());
            }
            // Skalarart anpassen
            let scalar_s = if e.lit && dim == 1 {
                match (sc, plain_int(&s)) {
                    (Sc::F, true) => float_lit(&s),
                    (Sc::U, true) => format!("{s}u"),
                    (Sc::I, true) => format!("{s}i"),
                    (Sc::F, false) => format!("f32({s})"),
                    (Sc::U, false) => format!("u32({s})"),
                    (Sc::I, false) => format!("i32({s})"),
                    (Sc::B, _) => format!("({s} != 0)"),
                }
            } else if from == sc {
                s
            } else {
                let t = Ty::Num(sc, dim).wgsl();
                match (from, sc) {
                    (_, Sc::B) => format!("({s} != {}(0))", Ty::Num(from, dim).wgsl()),
                    (Sc::B, _) => format!("select({t}(0), {t}(1), {s})"),
                    _ => format!("{t}({s})"),
                }
            };
            let out = if dim == 1 && m > 1 { format!("{}({scalar_s})", Ty::Num(sc, m).wgsl()) } else { scalar_s };
            Ok(E::new(out, to.clone()))
        }
        // Untermatrix oben links (`(float3x3)instance.modelMatrix`)
        (Ty::Mat(r, c), Ty::Mat(r2, c2)) if r2 <= r && c2 <= c => {
            let cols: Vec<String> = (0..*c2)
                .map(|i| if r2 == r { format!("{}[{i}]", e.s) } else { format!("{}[{i}].{}", e.s, &XYZW[..*r2 as usize]) })
                .collect();
            Ok(E::new(format!("{}({})", to.wgsl(), cols.join(", ")), to.clone()))
        }
        (Ty::Num(_, 1), Ty::Mat(r, c)) => {
            let col = format!("vec{r}f({})", coerce(e.clone(), &F1)?.s);
            Ok(E::new(format!("{}({})", to.wgsl(), vec![col; *c as usize].join(", ")), to.clone()))
        }
        // `(Struktur)0`
        (Ty::Num(..), Ty::Struct(_) | Ty::Array(..)) if e.lit && e.s == "0" => Ok(E::new(format!("{}()", to.wgsl()), to.clone())),
        _ => Err(err()),
    }
}

fn to_bool(e: E) -> Result<E, String> {
    let n = e.ty.dim().max(1);
    coerce(e, &Ty::Num(Sc::B, n))
}

/// Gemeinsamer Typ zweier Operanden (Skalarart und Dimension), wie HLSL für arithmetische Operatoren.
fn common(a: &E, b: &E) -> Result<(Sc, u8), String> {
    let (Some(sa), Some(sb)) = (a.ty.scalar(), b.ty.scalar()) else {
        return Err(format!("Operanden {} und {}", a.ty.wgsl(), b.ty.wgsl()));
    };
    let sc = if a.lit && !b.lit && sb != Sc::B {
        sb
    } else if b.lit && !a.lit && sa != Sc::B {
        sa
    } else {
        promote(sa, sb)
    };
    let n = match (a.ty.dim(), b.ty.dim()) {
        (1, n) | (n, 1) => n,
        (n, m) => n.min(m),
    };
    Ok((sc, n))
}

pub fn binary(op: &str, a: E, b: E) -> Result<E, String> {
    match op {
        "&&" | "||" => {
            let n = a.ty.dim().max(b.ty.dim()).max(1);
            let t = Ty::Num(Sc::B, n);
            let a = coerce(a, &t)?;
            let b = coerce(b, &t)?;
            // Auf Vektoren wirkt HLSL komponentenweise (ohne Kurzschluss).
            let op = if n > 1 { &op[..1] } else { op };
            Ok(E::new(format!("({} {op} {})", a.s, b.s), t))
        }
        "<<" | ">>" => {
            let sa = a.ty.scalar().ok_or("Shift")?;
            if sa == Sc::F || sa == Sc::B {
                return Err("Shift auf float".into());
            }
            let n = a.ty.dim();
            let target = Ty::Num(if a.lit { Sc::U } else { sa }, n);
            let a = coerce(a, &target)?;
            let b = coerce(b, &Ty::Num(Sc::U, n))?;
            Ok(E::new(format!("({} {op} {})", a.s, b.s), target))
        }
        "*" | "/" | "+" | "-" if matches!(a.ty, Ty::Mat(..)) || matches!(b.ty, Ty::Mat(..)) => match (&a.ty, &b.ty, op) {
            (Ty::Mat(..), Ty::Num(_, 1), "*" | "/") => {
                let k = coerce(b, &F1)?.s;
                let k = if op == "/" { format!("(1.0 / {k})") } else { k };
                Ok(E::new(format!("({} * {k})", a.s), a.ty))
            }
            (Ty::Num(_, 1), Ty::Mat(..), "*") => {
                let k = coerce(a, &F1)?.s;
                Ok(E::new(format!("({} * {k})", b.s), b.ty))
            }
            (x, y, "+" | "-") if x == y => Ok(E::new(format!("({} {op} {})", a.s, b.s), a.ty)),
            _ => Err("Komponentenweise Matrixoperation nicht unterstützt".into()),
        },
        _ => {
            let (mut sc, n) = common(&a, &b)?;
            let cmp = matches!(op, "<" | ">" | "<=" | ">=" | "==" | "!=");
            let bitwise = matches!(op, "&" | "|" | "^");
            if bitwise && sc == Sc::F {
                return Err(format!("Operator {op} auf float"));
            }
            // Arithmetik auf bool rechnet in HLSL mit int.
            if sc == Sc::B && !bitwise && !matches!(op, "==" | "!=") {
                sc = Sc::I;
            }
            let lit = a.lit && b.lit;
            // Skalar mit Vektor ist in WGSL für Arithmetik erlaubt, nicht für Vergleiche/Bitoperationen.
            let wide = cmp || bitwise;
            let ta = if a.ty.dim() == 1 && !wide { Ty::Num(sc, 1) } else { Ty::Num(sc, n) };
            let tb = if b.ty.dim() == 1 && !wide { Ty::Num(sc, 1) } else { Ty::Num(sc, n) };
            let (ca, cb) = if lit { (a, b) } else { (coerce(a, &ta)?, coerce(b, &tb)?) };
            let ty = if cmp { Ty::Num(Sc::B, n) } else { Ty::Num(sc, n) };
            if op == "%" && sc == Sc::I && !lit {
                // Rest mit Vorzeichen des Dividenden. `%` lieferte unter Vulkan bei negativen Zahlen andere Werte.
                return Ok(E::new(format!("({0} - {1} * ({0} / {1}))", ca.s, cb.s), ty));
            }
            Ok(E { s: format!("({} {op} {})", ca.s, cb.s), ty, lit: lit && !cmp })
        }
    }
}

/// Konstruktor `float3(a, b)` bzw. `float3x3(zeile, …)`.
fn construct(ty: Ty, mut a: Vec<E>) -> Result<E, String> {
    if a.len() == 1 {
        return coerce(a.remove(0), &ty);
    }
    match &ty {
        Ty::Num(sc, n) => {
            let mut parts = Vec::new();
            let mut count = 0;
            for x in a {
                let d = x.ty.dim();
                count += d;
                parts.push(coerce(x, &Ty::Num(*sc, d))?.s);
            }
            if count != *n {
                return Err(format!("{} mit {count} Komponenten", ty.wgsl()));
            }
            Ok(E::new(format!("{}({})", ty.wgsl(), parts.join(", ")), ty))
        }
        Ty::Mat(r, c) => {
            let (r, c) = (*r, *c);
            // HLSL übergibt Zeilen (auch als ganze Matrizen), WGSL erwartet Spalten.
            let rows: Vec<String> = if a.len() == (r * c) as usize {
                let x = a.into_iter().map(|x| coerce(x, &F1).map(|e| e.s)).collect::<Result<Vec<_>, _>>()?;
                x.chunks(c as usize).map(|row| format!("vec{c}f({})", row.join(", "))).collect()
            } else {
                let mut rows = Vec::new();
                for x in a {
                    match x.ty {
                        Ty::Mat(r2, c2) if c2 == c => rows.extend((0..r2).map(|i| matrix_row(&x.s, c, &i.to_string()))),
                        Ty::Num(_, n) if n == c => rows.push(coerce(x, &Ty::Num(Sc::F, c))?.s),
                        t => return Err(format!("{} aus {}", ty.wgsl(), t.wgsl())),
                    }
                }
                rows
            };
            if rows.len() != r as usize {
                return Err(format!("{} mit {} Zeilen", ty.wgsl(), rows.len()));
            }
            Ok(E::new(format!("transpose(mat{r}x{c}f({}))", rows.join(", ")), ty))
        }
        _ => Err(format!("Konstruktor {}", ty.wgsl())),
    }
}

/// Zeile `idx` der Matrix `m` mit `cols` Spalten (WGSL indiziert spaltenweise).
fn matrix_row(m: &str, cols: u8, idx: &str) -> String {
    let parts: Vec<String> = (0..cols).map(|k| format!("{m}[{k}][{idx}]")).collect();
    format!("vec{cols}f({})", parts.join(", "))
}

/// Kosten, ein Argument an einen Parameter zu übergeben (`None` = passt nicht).
fn cost(from: &E, to: &Ty) -> Option<u32> {
    match (&from.ty, to) {
        (a, b) if a == b => Some(0),
        (Ty::Num(a, n), Ty::Num(b, m)) => {
            let kind = if a == b || from.lit { 0 } else { 1 };
            match (*n, *m) {
                (n, m) if n == m => Some(kind),
                (1, _) => Some(kind + 2),
                (n, m) if m < n => Some(kind + 4),
                _ => None,
            }
        }
        (Ty::Mat(r, c), Ty::Mat(r2, c2)) if r2 <= r && c2 <= c => Some(4),
        _ => None,
    }
}

fn load(p: &Place) -> E {
    match p {
        Place::Whole(s, ty) => E::new(s.clone(), ty.clone()),
        Place::Swizzle(s, sc, idx) => {
            E::new(format!("{s}.{}", idx.iter().map(|i| comp(*i)).collect::<String>()), Ty::Num(*sc, idx.len() as u8))
        }
        Place::Row(s, r, cols) => {
            let parts: Vec<String> = cols.iter().map(|c| format!("{s}[{c}][{r}]")).collect();
            let ty = Ty::Num(Sc::F, cols.len() as u8);
            E::new(if parts.len() == 1 { parts[0].clone() } else { format!("{}({})", ty.wgsl(), parts.join(", ")) }, ty)
        }
    }
}

/// Die Anweisung verlässt ihren Block immer.
fn ends(s: &Stmt) -> bool {
    match s {
        Stmt::Return(_) | Stmt::Break | Stmt::Continue => true,
        Stmt::Block(b) => b.iter().any(ends),
        Stmt::If(_, a, Some(b)) => ends(a) && ends(b),
        _ => false,
    }
}

impl<'h> Emitter<'h> {
    pub fn new(host: &'h mut dyn Host) -> Self {
        Emitter {
            host,
            lib: HashMap::new(),
            structs: HashMap::new(),
            globals: HashMap::new(),
            items: Vec::new(),
            done: HashMap::new(),
            used: BTreeSet::new(),
            depth: 0,
            hoist: Vec::new(),
            tmp: 0,
            vertex: false,
            clips: false,
            position: None,
        }
    }

    /// Deklarationen eines Abschnitts aufnehmen (`vertex`: Funktionen nur für diese Stufe, `None` = beide).
    pub fn add(&mut self, items: Vec<Item>, vertex: Option<bool>) {
        for item in items {
            match item {
                Item::Func(name, func) => self.lib.entry(name).or_default().push(LibFunc { func, vertex }),
                Item::Struct(name, fields) => {
                    self.structs.insert(name, fields);
                }
                Item::Global(ty, d) => {
                    self.globals.insert(d.name.clone(), (ty, d));
                }
            }
        }
    }

    fn temp(&mut self) -> String {
        self.tmp += 1;
        format!("t_{}", self.tmp)
    }

    // ------------------------------------------------------------------ Typen

    fn struct_wgsl(&self, name: &str) -> String {
        format!("S_{name}_{}", if self.vertex { "v" } else { "f" })
    }

    pub fn parse_type(&self, name: &str) -> Result<Ty, String> {
        let base = name.split('<').next().unwrap_or(name);
        if let Some((b, r, c)) = numeric(base) {
            let sc = match b {
                "bool" => Sc::B,
                "int" => Sc::I,
                "uint" => Sc::U,
                _ => Sc::F,
            };
            return match c {
                0 => Ok(Ty::Num(sc, r)),
                _ if sc == Sc::F && r > 1 && c > 1 => Ok(Ty::Mat(r, c)),
                _ => Err(format!("Typ {name} nicht unterstützt")),
            };
        }
        Ok(match base {
            "void" => Ty::Void,
            "texture2D" | "Texture2D" => Ty::Tex(TexKind::D2),
            "texture2DArray" | "Texture2DArray" => Ty::Tex(TexKind::Array),
            "sampler" | "SamplerState" => Ty::Sampler,
            _ if self.structs.contains_key(base) => Ty::Struct(self.struct_wgsl(base)),
            _ => return Err(format!("Typ {name} nicht unterstützt")),
        })
    }

    fn has_array(&self, t: &Ty) -> bool {
        match t {
            Ty::Array(..) | Ty::Mat(..) => true,
            Ty::Struct(s) => self.structs[&s[2..s.len() - 2]].iter().any(|f| f.array.is_some() || self.parse_type(&f.ty).is_ok_and(|t| self.has_array(&t))),
            _ => false,
        }
    }

    pub fn array_type(&self, ty: &str, array: Option<u32>) -> Result<Ty, String> {
        let t = self.parse_type(ty)?;
        Ok(match array {
            Some(n) => Ty::Array(Box::new(t), n),
            None => t,
        })
    }

    fn field(&mut self, strukt: &str, name: &str) -> Result<Ty, String> {
        let gsl = &strukt[2..strukt.len() - 2];
        let f = self.structs[gsl].iter().find(|f| f.name == name).cloned();
        let f = f.ok_or_else(|| format!("Feld {name} fehlt in {gsl}"))?;
        self.used.insert((strukt.to_string(), name.to_string()));
        self.array_type(&f.ty, f.array)
    }

    /// Benutzte Felder einer Struktur in der Reihenfolge des Quelltexts.
    pub fn used_fields(&self, gsl: &str, vertex: bool) -> Vec<Field> {
        let w = format!("S_{gsl}_{}", if vertex { "v" } else { "f" });
        let fields = self.structs.get(gsl).into_iter().flatten();
        fields.filter(|f| self.used.contains(&(w.clone(), f.name.clone()))).cloned().collect()
    }

    /// Feld als benutzt vormerken (Eingaben und Ergebnisse der Stufen in WGSL).
    pub fn mark_used(&mut self, gsl: &str, vertex: bool, name: &str) {
        self.used.insert((format!("S_{gsl}_{}", if vertex { "v" } else { "f" }), name.into()));
    }

    /// WGSL-Strukturen beider Stufen, verschachtelte zuerst.
    pub fn struct_items(&mut self) -> Result<Vec<(String, String)>, String> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut names: Vec<String> = self.structs.keys().cloned().collect();
        names.sort();
        for vertex in [true, false] {
            self.vertex = vertex;
            for n in &names {
                self.struct_item(n, &mut out)?;
            }
        }
        Ok(out)
    }

    fn struct_item(&mut self, gsl: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
        let w = self.struct_wgsl(gsl);
        if out.iter().any(|o| o.0 == w) {
            return Ok(());
        }
        let mut text = format!("struct {w} {{\n");
        let fields = self.used_fields(gsl, self.vertex);
        for f in &fields {
            let ty = self.array_type(&f.ty, f.array)?;
            if self.structs.contains_key(&f.ty) {
                self.struct_item(&f.ty, out)?;
            }
            text += &format!("    f_{}: {},\n", f.name, ty.wgsl());
        }
        if fields.is_empty() {
            text += "    unused: f32,\n";
        }
        out.push((w, text + "};\n"));
        Ok(())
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
                if matches!(name.as_str(), "true" | "false") {
                    return Ok(E::new(name.clone(), BOOL));
                }
                if let Some(g) = self.global(name)? {
                    return Ok(g);
                }
                self.host.global(name).unwrap_or_else(|| Err(format!("Unbekannter Bezeichner {name}")))
            }
            Expr::Member(base, m) => {
                let b = self.expr(scope, base)?;
                self.member(b, m)
            }
            Expr::Index(base, i) => {
                // `m[zeile][spalte]` ohne Umweg über die ganze Zeile
                if let Expr::Index(m, row) = &**base {
                    let mat = self.expr(scope, m)?;
                    if matches!(mat.ty, Ty::Mat(..)) {
                        let r = self.index(scope, row)?;
                        let c = self.index(scope, i)?;
                        return Ok(E::new(format!("{}[{c}][{r}]", mat.s), F1));
                    }
                }
                let b = self.expr(scope, base)?;
                let idx = self.index(scope, i)?;
                match &b.ty {
                    Ty::Array(t, _) => Ok(E::new(format!("{}[{idx}]", b.s), (**t).clone())),
                    Ty::Num(sc, n) if *n > 1 => Ok(E::new(format!("{}[{idx}]", b.s), Ty::Num(*sc, 1))),
                    Ty::Mat(_, c) => Ok(E::new(matrix_row(&b.s, *c, &idx), Ty::Num(Sc::F, *c))),
                    t => Err(format!("Index auf {}", t.wgsl())),
                }
            }
            Expr::Cast(ty, inner) => {
                let to = self.parse_type(ty)?;
                let v = self.expr(scope, inner)?;
                coerce(v, &to)
            }
            Expr::Unary(op, inner) => {
                let v = self.expr(scope, inner)?;
                match *op {
                    "-" if matches!(v.ty.scalar(), Some(Sc::U | Sc::B)) => {
                        // WGSL kennt kein Vorzeichen für u32; HLSL rechnet modulo 2³².
                        let t = Ty::Num(if v.ty.scalar() == Some(Sc::U) { Sc::U } else { Sc::I }, v.ty.dim());
                        let v = coerce(v, &t)?;
                        Ok(E::new(format!("({}(0) - {})", t.wgsl(), v.s), t))
                    }
                    "-" => Ok(E { s: format!("(-{})", v.s), ty: v.ty, lit: v.lit }),
                    "!" => {
                        let b = to_bool(v)?;
                        Ok(E::new(format!("(!{})", b.s), b.ty))
                    }
                    "~" => Ok(E::new(format!("(~{})", v.s), v.ty)),
                    _ => Err(format!("Operator {op}")),
                }
            }
            Expr::Binary(op, a, b) => {
                let a = self.expr(scope, a)?;
                let b = self.expr(scope, b)?;
                binary(op, a, b)
            }
            Expr::Ternary(c, a, b) => {
                let c = self.expr(scope, c)?;
                let a = self.expr(scope, a)?;
                let b = self.expr(scope, b)?;
                if a.ty.scalar().is_none() || b.ty.scalar().is_none() {
                    // Strukturen und Matrizen kennt `select` nicht.
                    if a.ty != b.ty || a.ty.resource() || a.ty == Ty::Void {
                        return Err(format!("?: mit {} und {}", a.ty.wgsl(), b.ty.wgsl()));
                    }
                    let c = coerce(c, &BOOL)?;
                    let t = self.temp();
                    self.hoist.push(format!("var {t} = {};", b.s));
                    self.hoist.push(format!("if {} {{ {t} = {}; }}", c.s, a.s));
                    return Ok(E::new(t, a.ty));
                }
                let (sc, n) = common(&a, &b)?;
                let n = if n == 1 { c.ty.dim().max(1) } else { n };
                let t = Ty::Num(sc, n);
                let a = coerce(a, &t)?;
                let b = coerce(b, &t)?;
                let cd = if c.ty.dim() <= 1 { 1 } else { n };
                let c = coerce(c, &Ty::Num(Sc::B, cd))?;
                Ok(E::new(format!("select({}, {}, {})", b.s, a.s, c.s), t))
            }
            Expr::Assign(op, lhs, rhs) => {
                let r = self.expr(scope, rhs)?;
                let p = self.place(scope, lhs)?;
                let v = if *op == "=" { r } else { binary(&op[..op.len() - 1], load(&p), r)? };
                self.store(&p, v)?;
                Ok(load(&p))
            }
            Expr::PostInc(op, lhs) => {
                let p = self.place(scope, lhs)?;
                let ty = load(&p).ty;
                let old = self.temp();
                self.hoist.push(format!("let {old} = {};", load(&p).s));
                let one = E { s: "1".into(), ty: Ty::Num(Sc::I, 1), lit: true };
                let v = binary(&op[..1], E::new(old.clone(), ty.clone()), one)?;
                self.store(&p, v)?;
                Ok(E::new(old, ty))
            }
            Expr::Comma(list) => {
                let mut last = E::new("", Ty::Void);
                for x in list {
                    last = self.expr(scope, x)?;
                }
                Ok(last)
            }
            Expr::List(_) => Err("Initialisierungsliste nur in Deklarationen".into()),
            Expr::Call(name, args) => self.call(scope, name, args),
        }
    }

    fn index(&mut self, scope: &mut Scope, i: &Expr) -> Result<String, String> {
        let i = self.expr(scope, i)?;
        Ok(match i.ty {
            Ty::Num(Sc::U, 1) => i.s,
            _ if i.lit && plain_int(&i.s) => i.s,
            _ => coerce(i, &Ty::Num(Sc::I, 1))?.s,
        })
    }

    /// Konstante auf oberster Ebene des Quelltexts.
    fn global(&mut self, name: &str) -> Result<Option<E>, String> {
        let Some((ty, d)) = self.globals.get(name).cloned() else { return Ok(None) };
        let t = self.array_type(&ty, d.array)?;
        let w = format!("gc_{name}");
        if !self.items.iter().any(|i| i.0 == w) {
            let outer = std::mem::take(&mut self.hoist);
            let init = match &d.init {
                Some(e) => format!(" = {}", self.initial(&mut Scope::new(), e, &t)?),
                None => String::new(),
            };
            if !std::mem::replace(&mut self.hoist, outer).is_empty() {
                return Err(format!("Konstante {name} mit Nebenwirkungen"));
            }
            self.items.push((w.clone(), format!("var<private> {w}: {}{init};\n", t.wgsl())));
        }
        Ok(Some(E::new(w, t)))
    }

    /// Anfangswert einer Deklaration einschließlich `{ … }`-Listen.
    fn initial(&mut self, scope: &mut Scope, e: &Expr, ty: &Ty) -> Result<String, String> {
        let Expr::List(list) = e else {
            let v = self.expr(scope, e)?;
            return Ok(coerce(v, ty)?.s);
        };
        match ty {
            Ty::Array(t, n) => {
                if list.len() != *n as usize {
                    return Err(format!("Liste mit {} statt {n} Werten", list.len()));
                }
                let parts = list.iter().map(|x| self.initial(scope, x, t)).collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{}({})", ty.wgsl(), parts.join(", ")))
            }
            Ty::Num(..) | Ty::Mat(..) => {
                let a = list.iter().map(|x| self.expr(scope, x)).collect::<Result<Vec<_>, _>>()?;
                Ok(construct(ty.clone(), a)?.s)
            }
            t => Err(format!("Liste für {}", t.wgsl())),
        }
    }

    fn member(&mut self, b: E, m: &str) -> Result<E, String> {
        match &b.ty {
            Ty::Struct(s) => {
                let ty = self.field(s, m)?;
                Ok(E::new(format!("{}.f_{m}", b.s), ty))
            }
            Ty::Num(sc, n) => {
                let idx = swizzle(m).ok_or_else(|| format!("Zugriff .{m} auf {}", b.ty.wgsl()))?;
                if idx.iter().any(|i| *i >= *n as usize) {
                    return Err(format!("Swizzle .{m} auf {}", b.ty.wgsl()));
                }
                let ty = Ty::Num(*sc, idx.len() as u8);
                if *n == 1 {
                    // HLSL erlaubt `x.x` und `x.xxx` auf Skalaren.
                    return if idx.len() == 1 { Ok(b) } else { coerce(b, &ty) };
                }
                let m: String = idx.iter().map(|i| comp(*i)).collect();
                Ok(E::new(format!("{}.{m}", b.s), ty))
            }
            t => Err(format!("Zugriff .{m} auf {}", t.wgsl())),
        }
    }

    // ------------------------------------------------------------------ Zuweisungen

    fn place(&mut self, scope: &mut Scope, e: &Expr) -> Result<Place, String> {
        Ok(match e {
            Expr::Member(base, m) => {
                let b = self.place(scope, base)?;
                match (&b, swizzle(m)) {
                    (Place::Whole(s, ty @ Ty::Struct(_)), _) => {
                        let v = self.member(E::new(s.clone(), ty.clone()), m)?;
                        Place::Whole(v.s, v.ty)
                    }
                    (Place::Whole(s, Ty::Num(sc, 1)), Some(idx)) if idx == [0] => Place::Whole(s.clone(), Ty::Num(*sc, 1)),
                    (Place::Whole(s, Ty::Num(sc, n)), Some(idx)) if *n > 1 && idx.iter().all(|i| *i < *n as usize) => {
                        Place::Swizzle(s.clone(), *sc, idx)
                    }
                    (Place::Swizzle(s, sc, old), Some(idx)) if idx.iter().all(|i| *i < old.len()) => {
                        Place::Swizzle(s.clone(), *sc, idx.iter().map(|i| old[*i]).collect())
                    }
                    (Place::Row(s, r, old), Some(idx)) if idx.iter().all(|i| *i < old.len()) => {
                        Place::Row(s.clone(), r.clone(), idx.iter().map(|i| old[*i]).collect())
                    }
                    _ => return Err(format!("Zuweisung an .{m} von {}", load(&b).ty.wgsl())),
                }
            }
            Expr::Index(base, i) => {
                let b = self.place(scope, base)?;
                let i = self.index(scope, i)?;
                match &b {
                    Place::Whole(s, Ty::Array(t, _)) => Place::Whole(format!("{s}[{i}]"), (**t).clone()),
                    Place::Whole(s, Ty::Num(sc, n)) if *n > 1 => Place::Whole(format!("{s}[{i}]"), Ty::Num(*sc, 1)),
                    Place::Swizzle(s, sc, old) if i.parse::<usize>().is_ok_and(|i| i < old.len()) => {
                        Place::Swizzle(s.clone(), *sc, vec![old[i.parse::<usize>().unwrap()]])
                    }
                    Place::Whole(s, Ty::Mat(_, c)) => Place::Row(s.clone(), i, (0..*c as usize).collect()),
                    Place::Row(s, r, cols) if cols.iter().enumerate().all(|(k, c)| k == *c) => Place::Whole(format!("{s}[{i}][{r}]"), F1),
                    _ => return Err(format!("Zuweisung an Element von {}", load(&b).ty.wgsl())),
                }
            }
            Expr::Var(_) => {
                let v = self.expr(scope, e)?;
                Place::Whole(v.s, v.ty)
            }
            _ => return Err("Zuweisung an einen Ausdruck".into()),
        })
    }

    fn store(&mut self, p: &Place, v: E) -> Result<(), String> {
        let v = coerce(v, &load(p).ty)?;
        match p {
            Place::Whole(s, _) => self.hoist.push(format!("{s} = {};", v.s)),
            Place::Swizzle(s, _, idx) if idx.len() == 1 => self.hoist.push(format!("{s}.{} = {};", comp(idx[0]), v.s)),
            Place::Swizzle(s, _, idx) => {
                // WGSL erlaubt keine Zuweisung an mehrere Komponenten gleichzeitig.
                let t = self.temp();
                self.hoist.push(format!("let {t} = {};", v.s));
                for (i, c) in idx.iter().enumerate() {
                    self.hoist.push(format!("{s}.{} = {t}.{};", comp(*c), comp(i)));
                }
            }
            Place::Row(s, r, cols) => {
                let t = self.temp();
                self.hoist.push(format!("let {t} = {};", v.s));
                for (i, c) in cols.iter().enumerate() {
                    let x = if cols.len() == 1 { t.clone() } else { format!("{t}.{}", comp(i)) };
                    self.hoist.push(format!("{s}[{c}][{r}] = {x};"));
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ Aufrufe

    fn call(&mut self, scope: &mut Scope, name: &str, args: &[Expr]) -> Result<E, String> {
        // Funktionen des Quelltexts haben Vorrang vor Engine und HLSL (Shader definieren eigene Varianten).
        if self.lib.get(name).is_some_and(|c| c.iter().any(|c| c.vertex.is_none_or(|v| v == self.vertex))) {
            return self.user_call(scope, name, args);
        }
        match (name, args.len()) {
            ("sincos", 3) => {
                let x = self.expr(scope, &args[0])?;
                let ty = Ty::Num(Sc::F, x.ty.dim());
                let x = coerce(x, &ty)?;
                let t = self.temp();
                self.hoist.push(format!("let {t} = {};", x.s));
                for (f, a) in [("sin", &args[1]), ("cos", &args[2])] {
                    let p = self.place(scope, a)?;
                    self.store(&p, E::new(format!("{f}({t})"), ty.clone()))?;
                }
                return Ok(E::new("", Ty::Void));
            }
            ("modf", 2) => {
                let x = self.expr(scope, &args[0])?;
                let ty = Ty::Num(Sc::F, x.ty.dim());
                let x = coerce(x, &ty)?;
                let p = self.place(scope, &args[1])?;
                let t = self.temp();
                self.hoist.push(format!("let {t} = {};", x.s));
                self.store(&p, E::new(format!("trunc({t})"), ty.clone()))?;
                return Ok(E::new(format!("({t} - trunc({t}))"), ty));
            }
            ("clip", 1) => {
                let x = self.expr(scope, &args[0])?;
                let n = x.ty.dim();
                let x = coerce(x, &Ty::Num(Sc::F, n))?;
                let c = if n == 1 { format!("{} < 0.0", x.s) } else { format!("any({} < vec{n}f(0.0))", x.s) };
                self.hoist.push(format!("if {c} {{ gsl_kill = true; }}"));
                self.clips = true;
                return Ok(E::new("", Ty::Void));
            }
            _ => {}
        }
        let a = args.iter().map(|x| self.expr(scope, x)).collect::<Result<Vec<_>, _>>()?;
        if super::syntax::is_type(name) {
            return construct(self.parse_type(name)?, a);
        }
        if let Some(r) = super::intrinsics::call(name, &a, self.vertex)? {
            return Ok(r);
        }
        let vertex = self.vertex;
        let r = self.host.call(name, &a, vertex).unwrap_or_else(|| Err(format!("Unbekannte Funktion {name}")))?;
        if r.ty == Ty::Void {
            self.hoist.push(format!("{};", r.s));
            return Ok(E::new("", Ty::Void));
        }
        Ok(r)
    }

    fn user_call(&mut self, scope: &mut Scope, name: &str, args: &[Expr]) -> Result<E, String> {
        let vertex = self.vertex;
        let cands: Vec<LibFunc> = self.lib[name].iter().filter(|c| c.vertex.is_none_or(|v| v == vertex)).cloned().collect();
        let values = args.iter().map(|x| self.expr(scope, x)).collect::<Result<Vec<_>, _>>()?;
        let mut first_err = None;
        let mut best: Option<(u32, Func, Vec<Ty>)> = None;
        for c in cands {
            let typed = c.func.and_then(|f| {
                let t = f.params.iter().map(|p| self.array_type(&p.ty, p.array)).collect::<Result<Vec<_>, _>>()?;
                Ok((f, t))
            });
            let (f, types) = match typed {
                Ok(x) => x,
                Err(e) => {
                    first_err.get_or_insert(format!("{name}: {e}"));
                    continue;
                }
            };
            if args.len() > f.params.len() || f.params[args.len()..].iter().any(|p| p.default.is_none()) {
                continue;
            }
            let Some(cost) = values.iter().zip(&types).map(|(v, t)| cost(v, t)).sum::<Option<u32>>() else { continue };
            // Bei Gleichstand gilt die zuletzt definierte Fassung (Shader überschreiben Includes).
            if best.as_ref().is_none_or(|b| cost <= b.0) {
                best = Some((cost, f, types));
            }
        }
        let Some((_, func, params)) = best else {
            let types: Vec<String> = values.iter().map(|v| v.ty.wgsl()).collect();
            return Err(first_err.unwrap_or_else(|| format!("Keine passende Fassung von {name}({})", types.join(", "))));
        };
        let by_ref: Vec<bool> =
            func.params.iter().enumerate().map(|(i, p)| p.out || p.reference && self.mutates(&func, i, 0)).collect();
        let mut call_args = Vec::new();
        let mut resources = Vec::new();
        let mut back = Vec::new();
        for (i, t) in params.iter().enumerate() {
            let v = match (values.get(i), &func.params[i].default) {
                (Some(v), _) => v.clone(),
                (None, Some(d)) => self.expr(&mut Scope::new(), d)?,
                (None, None) => unreachable!("oben geprüft"),
            };
            if t.resource() {
                resources.push(v.s);
            } else if by_ref[i] {
                let p = self.place(scope, &args[i])?;
                let tmp = self.temp();
                self.hoist.push(format!("var {tmp} = {};", coerce(load(&p), t)?.s));
                call_args.push(format!("&{tmp}"));
                back.push((p, E::new(tmp, t.clone())));
            } else {
                call_args.push(coerce(v, t)?.s);
            }
        }
        let key = (name.to_string(), params.clone(), resources, vertex);
        let (wname, ret) = match self.done.get(&key) {
            Some(x) => x.clone(),
            None => self.emit_function(&func, &params, &by_ref, key)?,
        };
        let call = format!("{wname}({})", call_args.join(", "));
        if back.is_empty() && ret != Ty::Void {
            return Ok(E::new(call, ret));
        }
        // `out`-Parameter: Aufruf als eigene Anweisung, danach die Werte zurückschreiben.
        let result = if ret == Ty::Void {
            self.hoist.push(format!("{call};"));
            String::new()
        } else {
            let r = self.temp();
            self.hoist.push(format!("let {r} = {call};"));
            r
        };
        for (p, v) in back {
            self.store(&p, v)?;
        }
        Ok(E::new(result, ret))
    }

    fn emit_function(&mut self, f: &Func, params: &[Ty], by_ref: &[bool], key: Key) -> Result<(String, Ty), String> {
        if self.depth > 32 {
            return Err(format!("Rekursion in {}", f.name));
        }
        let ret = self.parse_type(&f.ret)?;
        let mut scope = Scope::new();
        let mut head = Vec::new();
        let mut prologue = String::new();
        let mut resources = key.2.iter();
        for (i, ((p, t), r)) in f.params.iter().zip(params).zip(by_ref).enumerate() {
            if t.resource() {
                // Texturen und Sampler sind keine Werte: die Funktion wird je Textur einmal erzeugt.
                scope.define(&p.name, resources.next().unwrap().clone(), t.clone());
            } else if *r {
                head.push(format!("p_{}: ptr<function, {}>", p.name, t.wgsl()));
                scope.define(&p.name, format!("(*p_{})", p.name), t.clone());
            } else if !self.has_array(t) && !self.mutates(f, i, 0) {
                head.push(format!("a_{}: {}", p.name, t.wgsl()));
                scope.define(&p.name, format!("a_{}", p.name), t.clone());
            } else {
                // Eigene Kopie: HLSL darf Parameter ändern, WGSL indiziert Arrays nur in Variablen dynamisch.
                head.push(format!("a_{}: {}", p.name, t.wgsl()));
                prologue += &format!("    var l_{0} = a_{0};\n", p.name);
                scope.define(&p.name, format!("l_{}", p.name), t.clone());
            }
        }
        self.depth += 1;
        let hoist = std::mem::take(&mut self.hoist);
        let position = self.position.take();
        let body = self.block_body(&mut scope, &f.body, &ret, 1);
        let inner = std::mem::replace(&mut self.position, position);
        self.hoist = hoist;
        self.depth -= 1;
        let body = body.map_err(|e| format!("{}: {e}", inner.unwrap_or_else(|| f.name.clone())))?;
        let ret_s = if ret == Ty::Void { String::new() } else { format!(" -> {}", ret.wgsl()) };
        // Nicht jeder Zweig endet mit return (GIANTS verlässt sich auf den Compiler); ein Standardwert genügt.
        let tail = if ret == Ty::Void { String::new() } else { format!("    return {}();\n", ret.wgsl()) };
        let wname = format!("gf_{}_{}", f.name, self.done.len());
        let text = format!("fn {wname}({}){ret_s} {{\n{prologue}{body}{tail}}}\n", head.join(", "));
        self.items.push((wname.clone(), text));
        self.done.insert(key, (wname.clone(), ret.clone()));
        Ok((wname, ret))
    }

    /// Einstiegsfunktion des Basisshaders übersetzen (Parameter per Wert). Ergebnis: WGSL-Name.
    pub fn entry(&mut self, name: &str) -> Result<String, String> {
        let c = self.lib.get(name).and_then(|c| c.last()).cloned().ok_or_else(|| format!("{name} fehlt im Basisshader"))?;
        let f = c.func.map_err(|e| format!("{name}: {e}"))?;
        let params = f.params.iter().map(|p| self.parse_type(&p.ty)).collect::<Result<Vec<_>, _>>()?;
        let by_ref = vec![false; params.len()];
        let key = (name.to_string(), params.clone(), Vec::new(), self.vertex);
        Ok(self.emit_function(&f, &params, &by_ref, key)?.0)
    }

    // ------------------------------------------------------------------ Anweisungen

    /// Anweisungen in einem neuen Gültigkeitsbereich (`depth` = Einrückung).
    fn block_body(&mut self, scope: &mut Scope, stmts: &[Stmt], ret: &Ty, depth: usize) -> Result<String, String> {
        scope.levels.push(HashMap::new());
        let mut out = String::new();
        let mut dead = false;
        for s in stmts {
            // Code hinter `return` (mehrere aktive Varianten hintereinander) ist unerreichbar.
            if dead && !matches!(s, Stmt::Mark(_)) {
                continue;
            }
            out += &self.stmt(scope, s, ret, depth)?;
            dead |= ends(s);
        }
        scope.levels.pop();
        Ok(out)
    }

    /// Vorgezogene Anweisungen und danach `line`.
    fn flush(&mut self, ind: &str, line: &str) -> String {
        let mut out: String = self.hoist.drain(..).map(|h| format!("{ind}{h}\n")).collect();
        if !line.is_empty() {
            out += &format!("{ind}{line}\n");
        }
        out
    }

    fn condition(&mut self, scope: &mut Scope, c: &Expr) -> Result<String, String> {
        let c = self.expr(scope, c)?;
        Ok(coerce(c, &BOOL)?.s)
    }

    fn looping(&mut self, scope: &mut Scope, cond: Option<&Expr>, step: Option<&Expr>, body: &Stmt, ret: &Ty, depth: usize) -> Result<String, String> {
        let ind = "    ".repeat(depth);
        let inner = "    ".repeat(depth + 1);
        let mut out = format!("{ind}loop {{\n");
        if let Some(c) = cond {
            let c = self.condition(scope, c)?;
            out += &self.flush(&inner, &format!("if !({c}) {{ break; }}"));
        }
        out += &format!("{inner}{{\n{}{inner}}}\n", self.branch(scope, body, ret, depth + 1)?);
        if let Some(s) = step {
            self.expr(scope, s)?;
            let s = self.flush(&format!("{inner}    "), "");
            out += &format!("{inner}continuing {{\n{s}{inner}}}\n");
        }
        Ok(out + &format!("{ind}}}\n"))
    }

    fn stmt(&mut self, scope: &mut Scope, s: &Stmt, ret: &Ty, depth: usize) -> Result<String, String> {
        let ind = "    ".repeat(depth);
        Ok(match s {
            Stmt::Empty => String::new(),
            Stmt::Mark(p) => {
                self.position.clone_from(p);
                String::new()
            }
            Stmt::Block(b) => format!("{ind}{{\n{}{ind}}}\n", self.block_body(scope, b, ret, depth + 1)?),
            Stmt::Decl { ty, vars, .. } => {
                let mut out = String::new();
                for d in vars {
                    let vt = self.array_type(ty, d.array)?;
                    let init = d.init.as_ref().map(|e| self.initial(scope, e, &vt)).transpose()?;
                    // Gleicher Name im selben Block: Einfügepunkte teilen sich den Rumpf mit dem Basisshader.
                    let mut w = format!("l_{}", d.name);
                    if scope.levels.last().unwrap().contains_key(&d.name) {
                        w = format!("{w}_{}", self.temp());
                    }
                    out += &match init {
                        Some(i) => self.flush(&ind, &format!("var {w}: {} = {i};", vt.wgsl())),
                        None => format!("{ind}var {w}: {};\n", vt.wgsl()),
                    };
                    scope.define(&d.name, w, vt);
                }
                out
            }
            Stmt::Expr(e) => {
                let v = self.expr(scope, e)?;
                // Zuweisungen stehen schon in `hoist`; übrig bleiben Aufrufe, deren Ergebnis niemand liest.
                let line = match e {
                    Expr::Call(..) if v.s.starts_with("gf_") => format!("_ = {};", v.s),
                    _ => String::new(),
                };
                self.flush(&ind, &line)
            }
            Stmt::If(c, a, b) => {
                let c = self.condition(scope, c)?;
                let mut out = self.flush(&ind, "");
                out += &format!("{ind}if {c} {{\n{}{ind}}}", self.branch(scope, a, ret, depth)?);
                if let Some(b) = b {
                    out += &format!(" else {{\n{}{ind}}}", self.branch(scope, b, ret, depth)?);
                }
                out + "\n"
            }
            Stmt::For(init, cond, step, body) => {
                scope.levels.push(HashMap::new());
                let mut out = format!("{ind}{{\n");
                if let Some(s) = init {
                    out += &self.stmt(scope, s, ret, depth + 1)?;
                }
                out += &self.looping(scope, cond.as_ref(), step.as_ref(), body, ret, depth + 1)?;
                scope.levels.pop();
                out + &format!("{ind}}}\n")
            }
            Stmt::While(c, body) => self.looping(scope, Some(c), None, body, ret, depth)?,
            Stmt::DoWhile(body, c) => {
                let inner = "    ".repeat(depth + 1);
                let b = self.branch(scope, body, ret, depth + 1)?;
                let c = self.condition(scope, c)?;
                let c = self.flush(&format!("{inner}    "), &format!("break if !({c});"));
                format!("{ind}loop {{\n{inner}{{\n{b}{inner}}}\n{inner}continuing {{\n{c}{inner}}}\n{ind}}}\n")
            }
            Stmt::Switch(c, cases) => {
                let c = self.expr(scope, c)?;
                let t = if c.ty == Ty::Num(Sc::U, 1) { c.ty.clone() } else { Ty::Num(Sc::I, 1) };
                let c = coerce(c, &t)?;
                let mut out = self.flush(&ind, &format!("switch {} {{", c.s));
                let mut default = false;
                for (labels, body) in cases {
                    let mut l = Vec::new();
                    for x in labels {
                        l.push(match x {
                            Some(x) => {
                                let v = self.expr(scope, x)?;
                                coerce(v, &t)?.s
                            }
                            None => {
                                default = true;
                                "default".into()
                            }
                        });
                    }
                    out += &format!("{ind}    case {}: {{\n{}{ind}    }}\n", l.join(", "), self.block_body(scope, body, ret, depth + 2)?);
                }
                if !default {
                    out += &format!("{ind}    default: {{}}\n");
                }
                out + &format!("{ind}}}\n")
            }
            Stmt::Return(Some(e)) => {
                let v = self.expr(scope, e)?;
                if *ret == Ty::Void {
                    return Ok(self.flush(&ind, "return;"));
                }
                let v = coerce(v, ret)?;
                self.flush(&ind, &format!("return {};", v.s))
            }
            Stmt::Return(None) => format!("{ind}return{};\n", if *ret == Ty::Void { String::new() } else { format!(" {}()", ret.wgsl()) }),
            Stmt::Break => format!("{ind}break;\n"),
            Stmt::Continue => format!("{ind}continue;\n"),
            // FXC erlaubt discard nicht in Funktionen mit Rückgabewert (X3507): merken, verwerfen im Einstiegspunkt.
            Stmt::Discard => {
                self.clips = true;
                format!("{ind}gsl_kill = true;\n")
            }
        })
    }

    fn branch(&mut self, scope: &mut Scope, s: &Stmt, ret: &Ty, depth: usize) -> Result<String, String> {
        match s {
            Stmt::Block(b) => self.block_body(scope, b, ret, depth + 1),
            other => self.block_body(scope, std::slice::from_ref(other), ret, depth + 1),
        }
    }
}
