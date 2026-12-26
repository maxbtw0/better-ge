//! Eingebaute HLSL-/GSL-Funktionen und die Frage, ob eine Funktion ihren Parameter ändert.
use super::emit::{binary, coerce, promote, Emitter, Sc, Ty, BOOL, E, F1, F2, F3};
use super::syntax::{Expr, Func, Stmt};

/// Argumente auf gemeinsame Skalarart und Dimension bringen.
fn unify(name: &str, args: &[E]) -> Result<(Vec<String>, Ty), String> {
    let mut sc = None;
    let mut n = 1;
    for x in args {
        let s = x.ty.scalar().ok_or_else(|| t!("{name}: argument {}", x.ty.wgsl()))?;
        if !x.lit {
            sc = Some(sc.map_or(s, |o| promote(o, s)));
        }
        n = n.max(x.ty.dim());
    }
    // Nur Literale: wie HLSL mit float weiterrechnen
    let sc = match sc.unwrap_or(Sc::F) {
        Sc::B => Sc::I,
        s => s,
    };
    let ty = Ty::Num(sc, n);
    let s = args.iter().map(|x| coerce(x.clone(), &ty).map(|e| e.s)).collect::<Result<Vec<_>, _>>()?;
    Ok((s, ty))
}

fn float_fn(wgsl: &str, args: &[E]) -> Result<E, String> {
    let n = args.iter().map(|x| x.ty.dim()).max().unwrap_or(1);
    let ty = Ty::Num(Sc::F, n);
    let s = args.iter().map(|x| coerce(x.clone(), &ty).map(|e| e.s)).collect::<Result<Vec<_>, _>>()?;
    Ok(E::new(format!("{wgsl}({})", s.join(", ")), ty))
}

fn bits(sc: Sc, a: &E) -> E {
    let ty = Ty::Num(sc, a.ty.dim());
    E::new(format!("bitcast<{}>({})", ty.wgsl(), a.s), ty)
}

/// `None`: kein eingebauter Name.
pub fn call(name: &str, a: &[E], vertex: bool) -> Result<Option<E>, String> {
    let pair = || -> Result<(String, String, u8), String> {
        let n = a[0].ty.dim().max(a[1].ty.dim());
        let ty = Ty::Num(Sc::F, n);
        Ok((coerce(a[0].clone(), &ty)?.s, coerce(a[1].clone(), &ty)?.s, n))
    };
    let r = match (name, a.len()) {
        ("abs", 1) | ("min" | "max", 2) | ("clamp", 3) => {
            let (s, ty) = unify(name, a)?;
            E::new(format!("{name}({})", s.join(", ")), ty)
        }
        ("sign", 1) => {
            let (s, ty) = unify(name, a)?;
            let ty = if ty.scalar() == Some(Sc::U) { Ty::Num(Sc::I, ty.dim()) } else { ty };
            E::new(format!("sign({}({}))", ty.wgsl(), s[0]), ty)
        }
        (
            "floor" | "ceil" | "round" | "trunc" | "sqrt" | "exp" | "exp2" | "log" | "log2" | "sin" | "cos" | "tan" | "asin" | "acos"
            | "atan" | "sinh" | "cosh" | "tanh" | "saturate" | "normalize" | "radians" | "degrees",
            1,
        )
        | ("pow" | "step" | "atan2" | "reflect", 2)
        | ("smoothstep", 3) => float_fn(name, a)?,
        ("log10", 1) => {
            let e = float_fn("log2", a)?;
            E::new(format!("({} * 0.30103)", e.s), e.ty)
        }
        ("frac", 1) => float_fn("fract", a)?,
        ("rsqrt", 1) => float_fn("inverseSqrt", a)?,
        ("rcp", 1) => {
            let e = coerce(a[0].clone(), &Ty::Num(Sc::F, a[0].ty.dim()))?;
            E::new(format!("(1.0 / {})", e.s), e.ty)
        }
        ("mad", 3) => binary("+", binary("*", a[0].clone(), a[1].clone())?, a[2].clone())?,
        ("ifloor" | "iceil", 1) => {
            let e = float_fn(&name[1..], a)?;
            let ty = Ty::Num(Sc::I, e.ty.dim());
            E::new(format!("{}({})", ty.wgsl(), e.s), ty)
        }
        ("ddx" | "ddy" | "ddx_fine" | "ddy_fine" | "ddx_coarse" | "ddy_coarse" | "fwidth", 1) => {
            if vertex {
                return Err(t!("{name} in the vertex shader"));
            }
            let wgsl = match name {
                "fwidth" => "fwidth",
                n if n.starts_with("ddx") => "dpdx",
                _ => "dpdy",
            };
            float_fn(wgsl, a)?
        }
        ("fmod", 2) => {
            // HLSL fmod = Rest mit Vorzeichen des Dividenden, wie WGSL %.
            let (x, y, n) = pair()?;
            E::new(format!("({x} % {y})"), Ty::Num(Sc::F, n))
        }
        ("lerp", 3) => {
            // Der Faktor darf bei Vektoren ein Skalar sein.
            let n = a.iter().map(|x| x.ty.dim()).max().unwrap();
            let ty = Ty::Num(Sc::F, n);
            let x = coerce(a[0].clone(), &ty)?;
            let y = coerce(a[1].clone(), &ty)?;
            let t = coerce(a[2].clone(), if a[2].ty.dim() == 1 { &F1 } else { &ty })?;
            E::new(format!("mix({}, {}, {})", x.s, y.s, t.s), ty)
        }
        ("dot", 2) => {
            let (x, y, n) = pair()?;
            E::new(if n == 1 { format!("({x} * {y})") } else { format!("dot({x}, {y})") }, F1)
        }
        ("cross", 2) => E::new(format!("cross({}, {})", coerce(a[0].clone(), &F3)?.s, coerce(a[1].clone(), &F3)?.s), F3),
        ("refract", 3) => {
            let (x, y, n) = pair()?;
            E::new(format!("refract({x}, {y}, {})", coerce(a[2].clone(), &F1)?.s), Ty::Num(Sc::F, n))
        }
        ("length", 1) => E::new(format!("length({})", coerce(a[0].clone(), &Ty::Num(Sc::F, a[0].ty.dim()))?.s), F1),
        ("distance", 2) => {
            let (x, y, _) = pair()?;
            E::new(format!("distance({x}, {y})"), F1)
        }
        ("transpose", 1) => match a[0].ty {
            Ty::Mat(r, c) => E::new(format!("transpose({})", a[0].s), Ty::Mat(c, r)),
            _ => return Err(t!("transpose without a matrix").into()),
        },
        ("determinant", 1) => E::new(format!("determinant({})", a[0].s), F1),
        ("inverse", 1) if a[0].ty == Ty::Mat(4, 4) => E::new(format!("gsl_inverse({})", a[0].s), Ty::Mat(4, 4)),
        ("any" | "all", 1) => {
            let b = coerce(a[0].clone(), &Ty::Num(Sc::B, a[0].ty.dim().max(1)))?;
            if b.ty.dim() == 1 { b } else { E::new(format!("{name}({})", b.s), BOOL) }
        }
        ("mul", 2) => mul(a[0].clone(), a[1].clone())?,
        // WGSL darf NaN-Vergleiche wegoptimieren, deshalb über das Bitmuster.
        ("isnan" | "isinf", 1) => {
            let n = a[0].ty.dim();
            let x = coerce(a[0].clone(), &Ty::Num(Sc::F, n))?.s;
            let u = Ty::Num(Sc::U, n).wgsl();
            let op = if name == "isnan" { ">" } else { "==" };
            E::new(format!("((bitcast<{u}>({x}) & {u}(0x7fffffffu)) {op} {u}(0x7f800000u))"), Ty::Num(Sc::B, n))
        }
        ("asuint" | "floatBitsToUint", 1) => bits(Sc::U, &a[0]),
        ("asint" | "floatBitsToInt", 1) => bits(Sc::I, &a[0]),
        ("asfloat" | "uintBitsToFloat" | "intBitsToFloat", 1) => bits(Sc::F, &a[0]),
        ("countbits", 1) => E::new(format!("countOneBits({})", a[0].s), a[0].ty.clone()),
        ("reversebits", 1) => E::new(format!("reverseBits({})", a[0].s), a[0].ty.clone()),
        ("unpackHalf2x16", 1) => E::new(format!("unpack2x16float({})", coerce(a[0].clone(), &Ty::Num(Sc::U, 1))?.s), F2),
        ("packHalf2x16", 1) => E::new(format!("pack2x16float({})", coerce(a[0].clone(), &F2)?.s), Ty::Num(Sc::U, 1)),
        _ => return Ok(None),
    };
    Ok(Some(r))
}

/// `mul(a, b)`: Matrixprodukt. Die Matrizen haben in WGSL dieselbe mathematische Bedeutung wie in GSL.
fn mul(a: E, b: E) -> Result<E, String> {
    match (&a.ty, &b.ty) {
        (Ty::Mat(r, c), Ty::Num(_, _)) => {
            let r = *r;
            let v = coerce(b, &Ty::Num(Sc::F, *c))?;
            Ok(E::new(format!("({} * {})", a.s, v.s), Ty::Num(Sc::F, r)))
        }
        (Ty::Num(_, _), Ty::Mat(r, c)) => {
            let c = *c;
            let v = coerce(a, &Ty::Num(Sc::F, *r))?;
            Ok(E::new(format!("({} * {})", v.s, b.s), Ty::Num(Sc::F, c)))
        }
        (Ty::Mat(r, c), Ty::Mat(r2, c2)) if c == r2 => Ok(E::new(format!("({} * {})", a.s, b.s), Ty::Mat(*r, *c2))),
        (Ty::Num(_, n), Ty::Num(_, m)) if *n > 1 && *m > 1 => Ok(call("dot", &[a, b], false)?.unwrap()),
        _ => binary("*", a, b),
    }
}

fn root(e: &Expr) -> Option<&str> {
    match e {
        Expr::Var(n) => Some(n),
        Expr::Member(b, _) | Expr::Index(b, _) => root(b),
        _ => None,
    }
}

/// Sucht Änderungen an der Variable `name`.
struct Walk<'a, 'h> {
    em: &'a Emitter<'h>,
    name: &'a str,
    depth: usize,
}

impl Walk<'_, '_> {
    fn target(&self, e: &Expr) -> bool {
        root(e) == Some(self.name)
    }

    fn expr(&self, e: &Expr) -> bool {
        match e {
            Expr::Num { .. } | Expr::Var(_) => false,
            Expr::Member(b, _) | Expr::Cast(_, b) | Expr::Unary(_, b) => self.expr(b),
            Expr::Index(a, b) | Expr::Binary(_, a, b) => self.expr(a) || self.expr(b),
            Expr::Ternary(a, b, c) => self.expr(a) || self.expr(b) || self.expr(c),
            Expr::List(v) | Expr::Comma(v) => v.iter().any(|e| self.expr(e)),
            Expr::PostInc(_, a) => self.target(a),
            Expr::Assign(_, a, b) => self.target(a) || self.expr(a) || self.expr(b),
            Expr::Call(n, args) => args.iter().enumerate().any(|(i, a)| self.expr(a) || self.target(a) && self.passes(n, args.len(), i)),
        }
    }

    /// Ändert `n` sein Argument `i`?
    fn passes(&self, n: &str, count: usize, i: usize) -> bool {
        if matches!((n, i), ("sincos", 1..=2) | ("modf", 1)) {
            return true;
        }
        self.em.lib.get(n).into_iter().flatten().filter_map(|c| c.func.as_ref().ok()).any(|f| {
            f.params.len() >= count
                && (f.params[i].out || f.params[i].reference && self.depth < 8 && self.em.mutates(f, i, self.depth + 1))
        })
    }

    fn stmt(&self, s: &Stmt) -> bool {
        match s {
            Stmt::Decl { vars, .. } => vars.iter().any(|v| v.init.as_ref().is_some_and(|e| self.expr(e))),
            Stmt::Expr(e) => self.expr(e),
            Stmt::If(c, a, b) => self.expr(c) || self.stmt(a) || b.as_ref().is_some_and(|b| self.stmt(b)),
            Stmt::For(a, b, c, d) => {
                a.as_ref().is_some_and(|a| self.stmt(a))
                    || b.as_ref().is_some_and(|b| self.expr(b))
                    || c.as_ref().is_some_and(|c| self.expr(c))
                    || self.stmt(d)
            }
            Stmt::While(c, b) | Stmt::DoWhile(b, c) => self.expr(c) || self.stmt(b),
            Stmt::Switch(c, cases) => self.expr(c) || cases.iter().any(|c| c.1.iter().any(|s| self.stmt(s))),
            Stmt::Return(e) => e.as_ref().is_some_and(|e| self.expr(e)),
            Stmt::Block(b) => b.iter().any(|s| self.stmt(s)),
            Stmt::Break | Stmt::Continue | Stmt::Discard | Stmt::Empty | Stmt::Mark(_) => false,
        }
    }
}

impl Emitter<'_> {
    /// Ändert die Funktion ihren Parameter `i` (direkt oder über weitere Aufrufe)?
    pub(super) fn mutates(&self, f: &Func, i: usize, depth: usize) -> bool {
        let w = Walk { em: self, name: &f.params[i].name, depth };
        f.body.iter().any(|s| w.stmt(s))
    }
}
