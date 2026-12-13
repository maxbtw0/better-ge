//! Lexer und Parser für die GIANTS Shader Language (HLSL-Teilmenge der CodeInjections).
//! Präprozessor-Direktiven und Makros sind vorher aufgelöst (siehe `super::source`).

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    /// Zahl; `float` = mit Punkt, Exponent oder Suffix `f`, `unsigned` = Suffix `u`.
    Num { text: String, float: bool, unsigned: bool },
    Punct(&'static str),
}

const PUNCTS: [&str; 45] = [
    "<<=", ">>=", "&&", "||", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "++", "--", "<<",
    ">>", "(", ")", "{", "}", "[", "]", ";", ",", ".", "?", ":", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|",
    "^", "~", "#",
];

pub fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    'outer: while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(src[s..i].to_string()));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let s = i;
            let mut float = false;
            while i < b.len() {
                let d = b[i] as char;
                if d.is_ascii_digit() {
                    i += 1;
                } else if d == '.' {
                    float = true;
                    i += 1;
                } else if (d == 'e' || d == 'E') && b.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == b'-' || *n == b'+') {
                    float = true;
                    i += 2;
                } else {
                    break;
                }
            }
            let mut text = src[s..i].to_string();
            let mut unsigned = false;
            match b.get(i).map(|&x| x as char) {
                Some('f' | 'F' | 'h' | 'H') => {
                    float = true;
                    i += 1;
                }
                Some('u' | 'U') => {
                    unsigned = true;
                    i += 1;
                }
                _ => {}
            }
            if text.starts_with('.') {
                text.insert(0, '0');
            }
            if text.ends_with('.') {
                text.push('0');
            }
            out.push(Tok::Num { text, float, unsigned });
            continue;
        }
        for p in PUNCTS {
            if src[i..].starts_with(p) {
                out.push(Tok::Punct(p));
                i += p.len();
                continue 'outer;
            }
        }
        return Err(format!("Unbekanntes Zeichen '{c}'"));
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num { text: String, float: bool, unsigned: bool },
    Var(String),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Cast(String, Box<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// Zuweisung (`=`, `+=`, …); `++`/`--` werden zu `+= 1`/`-= 1`.
    Assign(&'static str, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declarator {
    pub name: String,
    pub array: Option<u32>,
    pub init: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Decl { ty: String, constant: bool, vars: Vec<Declarator> },
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    While(Expr, Box<Stmt>),
    Return(Option<Expr>),
    Block(Vec<Stmt>),
    Break,
    Continue,
    Discard,
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub ty: String,
    pub name: String,
    pub out: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    pub ret: String,
    pub name: String,
    pub params: Vec<Param>,
    pub body: Vec<Stmt>,
}

/// Feld einer Struktur-Injektion (`VS_INPUT`, `VS_OUTPUT`, `FS_GLOBALS`, `OBJECT_PARAMETERS`).
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub ty: String,
    pub name: String,
    pub array: Option<u32>,
}

/// Bekannte Typnamen (Skalare, Vektoren, Matrizen, Engine-Strukturen und Ressourcen).
pub fn is_type(name: &str) -> bool {
    matches!(
        name,
        "void" | "bool" | "int" | "uint" | "float" | "half" | "float1" | "float2" | "float3" | "float4" | "half2" | "half3"
            | "half4" | "int2" | "int3" | "int4" | "uint2" | "uint3" | "uint4" | "bool2" | "bool3" | "bool4" | "float2x2"
            | "float3x3" | "float4x4" | "float3x4" | "float4x3" | "VS_INPUT" | "FS_INPUT" | "VS_OUTPUT" | "FS_GLOBALS"
            | "ObjectParameters" | "PerInstanceParameters" | "texture2D" | "texture2DArray" | "texture3D" | "textureCube"
            | "sampler" | "SamplerState"
    )
}

pub struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
}

impl<'a> Parser<'a> {
    pub fn new(t: &'a [Tok]) -> Self {
        Parser { t, i: 0 }
    }

    pub fn done(&self) -> bool {
        self.i >= self.t.len()
    }

    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.t.get(self.i + n)
    }

    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Some(Tok::Punct(q)) if *q == p)
    }

    fn is_ident(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(q)) if q == s)
    }

    fn eat(&mut self, p: &str) -> bool {
        if self.is(p) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, p: &str) -> Result<(), String> {
        if self.eat(p) {
            Ok(())
        } else {
            Err(format!("'{p}' erwartet, gefunden {}", self.here()))
        }
    }

    fn here(&self) -> String {
        match self.peek() {
            Some(Tok::Ident(s)) => format!("'{s}'"),
            Some(Tok::Num { text, .. }) => format!("'{text}'"),
            Some(Tok::Punct(p)) => format!("'{p}'"),
            None => "Ende".into(),
        }
    }

    fn ident(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(Tok::Ident(s)) => {
                let s = s.clone();
                self.i += 1;
                Ok(s)
            }
            _ => Err(format!("Bezeichner erwartet, gefunden {}", self.here())),
        }
    }

    /// Typname einschließlich `<float4>` von Texturen; ein `&` danach (Referenz) wird übersprungen.
    fn type_name(&mut self) -> Result<String, String> {
        let mut name = self.ident()?;
        if self.eat("<") {
            let inner = self.ident()?;
            self.expect(">")?;
            name = format!("{name}<{inner}>");
        }
        self.eat("&");
        Ok(name)
    }

    fn at_type(&self) -> bool {
        let mut n = 0;
        while matches!(self.peek_at(n), Some(Tok::Ident(s)) if matches!(s.as_str(), "const" | "static" | "inline" | "uniform")) {
            n += 1;
        }
        matches!(self.peek_at(n), Some(Tok::Ident(s)) if is_type(s))
            && matches!(self.peek_at(n + 1), Some(Tok::Ident(_)) | Some(Tok::Punct("<")) | Some(Tok::Punct("&")))
    }

    fn array_suffix(&mut self) -> Result<Option<u32>, String> {
        if !self.eat("[") {
            return Ok(None);
        }
        let n = match self.peek() {
            Some(Tok::Num { text, .. }) => text.parse::<u32>().map_err(|_| format!("Arraygröße {text}"))?,
            _ => return Err(format!("Arraygröße erwartet, gefunden {}", self.here())),
        };
        self.i += 1;
        self.expect("]")?;
        Ok(Some(n))
    }

    /// Felder einer Struktur-Injektion: `float3 name : TEXCOORDn;` usw.
    pub fn fields(&mut self) -> Result<Vec<Field>, String> {
        let mut out = Vec::new();
        while !self.done() {
            if self.eat(";") {
                continue;
            }
            while self.is_ident("nointerpolation") || self.is_ident("linear") || self.is_ident("centroid") {
                self.i += 1;
            }
            let ty = self.type_name()?;
            loop {
                let name = self.ident()?;
                let array = self.array_suffix()?;
                if self.eat(":") {
                    self.ident()?;
                }
                out.push(Field { ty: ty.clone(), name, array });
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(";")?;
        }
        Ok(out)
    }

    pub fn statements(&mut self) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        while !self.done() {
            out.push(self.statement()?);
        }
        Ok(out)
    }

    fn block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat("}") {
            if self.done() {
                return Err("Block nicht geschlossen".into());
            }
            out.push(self.statement()?);
        }
        Ok(out)
    }

    fn statement(&mut self) -> Result<Stmt, String> {
        if self.is("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        if self.eat(";") {
            return Ok(Stmt::Empty);
        }
        if let Some(Tok::Ident(k)) = self.peek() {
            match k.as_str() {
                "if" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    let then = Box::new(self.statement()?);
                    let els = if self.is_ident("else") {
                        self.i += 1;
                        Some(Box::new(self.statement()?))
                    } else {
                        None
                    };
                    return Ok(Stmt::If(c, then, els));
                }
                "for" => {
                    self.i += 1;
                    self.expect("(")?;
                    let init = if self.eat(";") { None } else { Some(Box::new(self.simple_statement()?)) };
                    let cond = if self.is(";") { None } else { Some(self.expr()?) };
                    self.expect(";")?;
                    let step = if self.is(")") { None } else { Some(self.expr()?) };
                    self.expect(")")?;
                    return Ok(Stmt::For(init, cond, step, Box::new(self.statement()?)));
                }
                "while" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    return Ok(Stmt::While(c, Box::new(self.statement()?)));
                }
                "return" => {
                    self.i += 1;
                    let v = if self.is(";") { None } else { Some(self.expr()?) };
                    self.expect(";")?;
                    return Ok(Stmt::Return(v));
                }
                "break" | "continue" | "discard" => {
                    let s = match k.as_str() {
                        "break" => Stmt::Break,
                        "continue" => Stmt::Continue,
                        _ => Stmt::Discard,
                    };
                    self.i += 1;
                    self.expect(";")?;
                    return Ok(s);
                }
                _ => {}
            }
        }
        self.simple_statement()
    }

    /// Deklaration oder Ausdruck mit abschließendem `;`.
    fn simple_statement(&mut self) -> Result<Stmt, String> {
        if self.at_type() {
            let mut constant = false;
            while let Some(Tok::Ident(k)) = self.peek() {
                match k.as_str() {
                    "const" => constant = true,
                    "static" | "inline" | "uniform" => {}
                    _ => break,
                }
                self.i += 1;
            }
            let ty = self.type_name()?;
            let mut vars = Vec::new();
            loop {
                let name = self.ident()?;
                let array = self.array_suffix()?;
                let init = if self.eat("=") { Some(self.assignment()?) } else { None };
                vars.push(Declarator { name, array, init });
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(";")?;
            return Ok(Stmt::Decl { ty, constant, vars });
        }
        let e = self.expr()?;
        self.expect(";")?;
        Ok(Stmt::Expr(e))
    }

    pub fn expr(&mut self) -> Result<Expr, String> {
        let e = self.assignment()?;
        if self.is(",") {
            return Err("Komma-Operator nicht unterstützt".into());
        }
        Ok(e)
    }

    fn assignment(&mut self) -> Result<Expr, String> {
        let lhs = self.ternary()?;
        for op in ["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="] {
            if self.eat(op) {
                let rhs = self.assignment()?;
                return Ok(Expr::Assign(op_static(op), Box::new(lhs), Box::new(rhs)));
            }
        }
        Ok(lhs)
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        let c = self.binary(0)?;
        if self.eat("?") {
            let a = self.assignment()?;
            self.expect(":")?;
            let b = self.assignment()?;
            return Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[&str]; 10] = [
            &["||"],
            &["&&"],
            &["|"],
            &["^"],
            &["&"],
            &["==", "!="],
            &["<", ">", "<=", ">="],
            &["<<", ">>"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut lhs = self.binary(level + 1)?;
        'next: loop {
            for op in LEVELS[level] {
                // `&` und `|` nicht mit `&&`/`||` oder Zuweisungen verwechseln (der Lexer liefert die längsten Token).
                if self.is(op) {
                    self.i += 1;
                    let rhs = self.binary(level + 1)?;
                    lhs = Expr::Binary(op_static(op), Box::new(lhs), Box::new(rhs));
                    continue 'next;
                }
            }
            return Ok(lhs);
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        for op in ["-", "+", "!", "~"] {
            if self.eat(op) {
                let e = self.unary()?;
                return Ok(if op == "+" { e } else { Expr::Unary(op_static(op), Box::new(e)) });
            }
        }
        for (op, a) in [("++", "+="), ("--", "-=")] {
            if self.eat(op) {
                let e = self.unary()?;
                return Ok(Expr::Assign(a, Box::new(e), Box::new(one())));
            }
        }
        // Cast `(float)x`
        if self.is("(")
            && matches!(self.peek_at(1), Some(Tok::Ident(s)) if is_type(s))
            && matches!(self.peek_at(2), Some(Tok::Punct(")")))
        {
            self.i += 1;
            let ty = self.ident()?;
            self.expect(")")?;
            let e = self.unary()?;
            return Ok(Expr::Cast(ty, Box::new(e)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        loop {
            if self.eat(".") {
                let m = self.ident()?;
                e = Expr::Member(Box::new(e), m);
            } else if self.eat("[") {
                let i = self.expr()?;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else if self.eat("++") {
                e = Expr::Assign("+=", Box::new(e), Box::new(one()));
            } else if self.eat("--") {
                e = Expr::Assign("-=", Box::new(e), Box::new(one()));
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Tok::Num { text, float, unsigned }) => {
                self.i += 1;
                Ok(Expr::Num { text, float, unsigned })
            }
            Some(Tok::Ident(name)) => {
                self.i += 1;
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.assignment()?);
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    return Ok(Expr::Call(name, args));
                }
                Ok(Expr::Var(name))
            }
            Some(Tok::Punct("(")) => {
                self.i += 1;
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            _ => Err(format!("Ausdruck erwartet, gefunden {}", self.here())),
        }
    }

    /// Funktionsdefinition an der aktuellen Stelle (`float3 name(params) { … }`); Prototypen ergeben `None`.
    pub fn function(&mut self) -> Result<Option<Func>, String> {
        while self.is_ident("inline") || self.is_ident("static") {
            self.i += 1;
        }
        let ret = self.type_name()?;
        let name = self.ident()?;
        self.expect("(")?;
        let mut params = Vec::new();
        if !self.eat(")") {
            loop {
                let mut out = false;
                while let Some(Tok::Ident(k)) = self.peek() {
                    match k.as_str() {
                        "in" | "const" | "uniform" => {}
                        "out" | "inout" => out = true,
                        _ => break,
                    }
                    self.i += 1;
                }
                let ty = self.type_name()?;
                let pname = self.ident()?;
                if self.array_suffix()?.is_some() {
                    return Err(format!("Array-Parameter in {name}"));
                }
                params.push(Param { ty, name: pname, out });
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        if self.eat(";") {
            return Ok(None);
        }
        let body = self.block()?;
        Ok(Some(Func { ret, name, params, body }))
    }
}

fn one() -> Expr {
    Expr::Num { text: "1".into(), float: false, unsigned: false }
}

fn op_static(op: &str) -> &'static str {
    PUNCTS.iter().find(|p| **p == op).copied().unwrap_or("?")
}

/// Top-Level-Funktionen einer Bibliothek. Prototypen und andere Konstrukte werden übersprungen. Fehler einer
/// Funktion werden erst gemeldet, wenn sie tatsächlich gebraucht wird; so bleiben Bibliotheken mit Sprachmitteln
/// nutzbar, die nur nicht benötigte Funktionen verwenden.
pub fn library(tokens: &[Tok]) -> Vec<(String, Result<Func, String>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let start = i;
        let mut j = i;
        while matches!(tokens.get(j), Some(Tok::Ident(s)) if s == "inline" || s == "static") {
            j += 1;
        }
        let is_fn = matches!(tokens.get(j), Some(Tok::Ident(s)) if is_type(s))
            && matches!(tokens.get(j + 1), Some(Tok::Ident(_)))
            && matches!(tokens.get(j + 2), Some(Tok::Punct("(")));
        if !is_fn {
            let mut depth = 0i32;
            while i < tokens.len() {
                match &tokens[i] {
                    Tok::Punct("{") => depth += 1,
                    Tok::Punct("}") => {
                        depth -= 1;
                        if depth <= 0 {
                            i += 1;
                            break;
                        }
                    }
                    Tok::Punct(";") if depth == 0 => {
                        i += 1;
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            if i == start {
                i += 1;
            }
            continue;
        }
        let Some(Tok::Ident(name)) = tokens.get(j + 1) else { unreachable!() };
        let name = name.clone();
        let mut k = j + 2;
        let mut paren = 0;
        while k < tokens.len() {
            match tokens[k] {
                Tok::Punct("(") => paren += 1,
                Tok::Punct(")") => {
                    paren -= 1;
                    if paren == 0 {
                        break;
                    }
                }
                _ => {}
            }
            k += 1;
        }
        k += 1;
        if !matches!(tokens.get(k), Some(Tok::Punct("{"))) {
            i = k + 1;
            continue;
        }
        let mut depth = 0;
        let mut end = k;
        while end < tokens.len() {
            match tokens[end] {
                Tok::Punct("{") => depth += 1,
                Tok::Punct("}") => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            end += 1;
        }
        let slice = &tokens[start..(end + 1).min(tokens.len())];
        let f = Parser::new(slice).function().and_then(|f| f.ok_or_else(|| format!("{name}: nur Prototyp")));
        out.push((name, f));
        i = end + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_statements_and_precedence() {
        let t = lex("float3 a = b.xyz * 2.0f + c[1] ? 1 : 0; a.yz -= -x++; float s, c2; sincos(a.x, s, c2); x = (float)(y > 0.5); u = (m >> (i * 2)) & 3U;").unwrap();
        let s = Parser::new(&t).statements().unwrap();
        assert_eq!(s.len(), 6);
        let Stmt::Decl { vars, .. } = &s[0] else { panic!() };
        assert!(matches!(vars[0].init, Some(Expr::Ternary(..))));
        assert!(matches!(&s[1], Stmt::Expr(Expr::Assign("-=", ..))));
        assert!(matches!(&s[4], Stmt::Expr(Expr::Assign("=", _, rhs)) if matches!(**rhs, Expr::Cast(..))));
        assert!(matches!(&s[5], Stmt::Expr(Expr::Assign("=", _, rhs)) if matches!(**rhs, Expr::Binary("&", ..))));
    }

    #[test]
    fn numbers_and_library() {
        let t = lex("1e-06 0.5f 3U .25 6.283185307179586").unwrap();
        assert_eq!(t[0], Tok::Num { text: "1e-06".into(), float: true, unsigned: false });
        assert_eq!(t[2], Tok::Num { text: "3".into(), float: false, unsigned: true });
        assert_eq!(t[3], Tok::Num { text: "0.25".into(), float: true, unsigned: false });
        let lib = lex("float a(float x); float a(float x){ return x; } struct S { float y; }; float3 b(VS_INPUT In, ObjectParameters& object){ return In.position.xyz; }").unwrap();
        let f = library(&lib);
        assert_eq!(f.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(f[1].1.as_ref().unwrap().params[1].ty, "ObjectParameters");
    }
}
