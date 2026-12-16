//! Lexer und Parser für die GIANTS Shader Language (HLSL-Teilmenge der CodeInjections).
//! Präprozessor-Direktiven und Makros sind vorher aufgelöst (siehe `super::pre`).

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
            if c == '0' && matches!(b.get(i + 1), Some(b'x' | b'X')) {
                let s = i + 2;
                i = s;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let v = u32::from_str_radix(&src[s..i], 16).map_err(|_| format!("Zahl 0x{}", &src[s..i]))?;
                let unsigned = matches!(b.get(i), Some(b'u' | b'U'));
                i += unsigned as usize;
                out.push(Tok::Num { text: v.to_string(), float: false, unsigned: unsigned || v > i32::MAX as u32 });
                continue;
            }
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
                Some('l' | 'L') => i += 1,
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
    /// Nachgestelltes `++`/`--`: Wert vor der Änderung.
    PostInc(&'static str, Box<Expr>),
    /// Initialisierungsliste `{ a, b }`.
    List(Vec<Expr>),
    /// `a, b` (in `for`-Schritten).
    Comma(Vec<Expr>),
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
    DoWhile(Box<Stmt>, Expr),
    /// `switch`: Zweige mit ihren Werten (leer = `default`).
    Switch(Expr, Vec<(Vec<Option<Expr>>, Vec<Stmt>)>),
    /// Einfügepunkt, aus dem die folgenden Anweisungen stammen (`None` = Basisshader), für Meldungen.
    Mark(Option<String>),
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
    /// `out`/`inout`.
    pub out: bool,
    /// Referenz (`ObjectParameters& object`): wirkt nur dann nach außen, wenn die Funktion sie ändert.
    pub reference: bool,
    pub array: Option<u32>,
    pub default: Option<Expr>,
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

/// Zahlentyp `float3`, `uint`, `float4x3`, … als (Grundtyp, Zeilen, Spalten); Skalare und Vektoren haben Spalten 0.
pub fn numeric(name: &str) -> Option<(&str, u8, u8)> {
    let base = ["float", "half", "double", "uint", "int", "bool"].into_iter().find(|b| name.starts_with(b))?;
    let d = |c: u8| (b'1'..=b'4').contains(&c).then(|| c - b'0');
    match name.as_bytes()[base.len()..] {
        [] => Some((base, 1, 0)),
        [n] => Some((base, d(n)?, 0)),
        [r, b'x', c] => Some((base, d(r)?, d(c)?)),
        _ => None,
    }
}

/// Eingebaute Typnamen. Strukturen erkennt der Parser an ihrer Stellung (`Name name`).
pub fn is_type(name: &str) -> bool {
    name == "void" || numeric(name).is_some() || is_resource(name)
}

pub fn is_resource(name: &str) -> bool {
    matches!(
        name,
        "texture2D" | "texture2DArray" | "texture3D" | "textureCube" | "Texture2D" | "Texture2DArray" | "TextureCube" | "sampler"
            | "SamplerState" | "textureBuffer" | "structBuffer"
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
        // Zwei Bezeichner hintereinander sind immer eine Deklaration (`TrunkOffsetStruct outVal;`).
        let Some(Tok::Ident(s)) = self.peek_at(n) else { return false };
        match self.peek_at(n + 1) {
            Some(Tok::Ident(_)) => true,
            Some(Tok::Punct("<")) => is_resource(s),
            Some(Tok::Punct("&")) => is_type(s),
            _ => false,
        }
    }

    fn array_suffix(&mut self) -> Result<Option<u32>, String> {
        if !self.eat("[") {
            return Ok(None);
        }
        let at = self.here();
        let n = const_int(&self.expr()?).filter(|n| *n > 0).ok_or_else(|| format!("Arraygröße erwartet, gefunden {at}"))? as u32;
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
            // Interpolations-Zusätze (`nointerp`, `linear`, …) stehen vor Typ und Name.
            while matches!((self.peek(), self.peek_at(1), self.peek_at(2)), (Some(Tok::Ident(_)), Some(Tok::Ident(_)), Some(Tok::Ident(_)))) {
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

    #[cfg(test)]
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
        // Attribute wie `[unroll]` oder `[loop]`
        if self.eat("[") {
            while !self.eat("]") {
                if self.done() {
                    return Err("']' fehlt".into());
                }
                self.i += 1;
            }
            return self.statement();
        }
        if let Some(Tok::Ident(k)) = self.peek() {
            if let Some(name) = k.strip_prefix(MARK) {
                let m = Stmt::Mark((!name.is_empty()).then(|| name.to_string()));
                self.i += 1;
                return Ok(m);
            }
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
                    let step = if self.is(")") { None } else { Some(self.comma()?) };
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
                "do" => {
                    self.i += 1;
                    let body = Box::new(self.statement()?);
                    if !self.is_ident("while") {
                        return Err(format!("'while' erwartet, gefunden {}", self.here()));
                    }
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    self.expect(";")?;
                    return Ok(Stmt::DoWhile(body, c));
                }
                "switch" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    return Ok(Stmt::Switch(c, self.cases()?));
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
                    // Weitere Zusätze der Engine (`autoclear float2 x;`)
                    _ if matches!((self.peek_at(1), self.peek_at(2)), (Some(Tok::Ident(_)), Some(Tok::Ident(_)))) => {}
                    _ => break,
                }
                self.i += 1;
            }
            let ty = self.type_name()?;
            let mut vars = Vec::new();
            loop {
                let name = self.ident()?;
                let array = self.array_suffix()?;
                let init = if self.eat("=") { Some(self.initializer()?) } else { None };
                vars.push(Declarator { name, array, init });
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(";")?;
            return Ok(Stmt::Decl { ty, constant, vars });
        }
        let e = self.comma()?;
        self.expect(";")?;
        Ok(Stmt::Expr(e))
    }

    fn initializer(&mut self) -> Result<Expr, String> {
        if !self.eat("{") {
            return self.assignment();
        }
        let mut v = Vec::new();
        while !self.eat("}") {
            v.push(self.initializer()?);
            if !self.eat(",") {
                self.expect("}")?;
                break;
            }
        }
        Ok(Expr::List(v))
    }

    /// Zweige eines `switch`. Jeder Zweig muss mit `break` oder `return` enden (kein Durchfallen in GSL-Shadern).
    fn cases(&mut self) -> Result<Vec<(Vec<Option<Expr>>, Vec<Stmt>)>, String> {
        self.expect("{")?;
        let mut out: Vec<(Vec<Option<Expr>>, Vec<Stmt>)> = Vec::new();
        while !self.eat("}") {
            let mut labels = Vec::new();
            loop {
                if self.is_ident("case") {
                    self.i += 1;
                    labels.push(Some(self.ternary()?));
                } else if self.is_ident("default") {
                    self.i += 1;
                    labels.push(None);
                } else {
                    break;
                }
                self.expect(":")?;
            }
            if labels.is_empty() {
                return Err(format!("'case' erwartet, gefunden {}", self.here()));
            }
            let mut body = Vec::new();
            while !self.is_ident("case") && !self.is_ident("default") && !self.is("}") {
                if self.done() {
                    return Err("switch nicht geschlossen".into());
                }
                body.push(self.statement()?);
            }
            let end = match body.last() {
                Some(Stmt::Block(b)) => b.last(),
                s => s,
            };
            if !self.is("}") && !matches!(end, Some(Stmt::Break | Stmt::Return(_) | Stmt::Discard | Stmt::Continue)) {
                return Err("switch-Zweig ohne break nicht unterstützt".into());
            }
            if matches!(body.last(), Some(Stmt::Break)) {
                body.pop();
            }
            out.push((labels, body));
        }
        Ok(out)
    }

    fn comma(&mut self) -> Result<Expr, String> {
        let first = self.assignment()?;
        if !self.is(",") {
            return Ok(first);
        }
        let mut v = vec![first];
        while self.eat(",") {
            v.push(self.assignment()?);
        }
        Ok(Expr::Comma(v))
    }

    pub fn expr(&mut self) -> Result<Expr, String> {
        self.assignment()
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
            // `(Struktur)0` bzw. `(Struktur)x`
            || self.is("(")
                && matches!(self.peek_at(1), Some(Tok::Ident(_)))
                && matches!(self.peek_at(2), Some(Tok::Punct(")")))
                && matches!(self.peek_at(3), Some(Tok::Ident(_) | Tok::Num { .. }))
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
                e = Expr::PostInc("+=", Box::new(e));
            } else if self.eat("--") {
                e = Expr::PostInc("-=", Box::new(e));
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
                if self.is_ident("void") && matches!(self.peek_at(1), Some(Tok::Punct(")"))) {
                    self.i += 2;
                    break;
                }
                let ty = self.type_name()?;
                let reference = matches!(self.t.get(self.i - 1), Some(Tok::Punct("&")));
                let pname = self.ident()?;
                let array = self.array_suffix()?;
                let default = if self.eat("=") { Some(self.ternary()?) } else { None };
                params.push(Param { ty, name: pname, out, reference, array, default });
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

/// Präfix der Marken, mit denen der Präprozessor Einfügepunkte im Quelltext kennzeichnet.
pub const MARK: &str = "__gsl_pos_";

/// Ganzzahl-Konstante (Arraygrößen).
fn const_int(e: &Expr) -> Option<i64> {
    Some(match e {
        Expr::Num { text, float: false, .. } => text.parse().ok()?,
        Expr::Unary("-", a) => -const_int(a)?,
        Expr::Binary(op, a, b) => {
            let (a, b) = (const_int(a)?, const_int(b)?);
            match *op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" => a.checked_div(b)?,
                "<<" => a << b,
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Deklaration auf oberster Ebene. Fehler einer Funktion werden erst gemeldet, wenn sie tatsächlich gebraucht wird; so
/// bleiben Bibliotheken nutzbar, die nur in nicht benötigten Funktionen fremde Sprachmittel verwenden.
pub enum Item {
    Func(String, Result<Func, String>),
    Struct(String, Vec<Field>),
    /// `static const float2 uvs[6] = { … };`
    Global(String, Declarator),
}

/// Funktionen, Strukturen und Konstanten des Quelltexts. Prototypen und anderes werden übersprungen.
pub fn library(tokens: &[Tok]) -> Result<Vec<Item>, String> {
    let punct = |k: usize, p: &str| matches!(tokens.get(k), Some(Tok::Punct(q)) if *q == p);
    let ident = |k: usize| match tokens.get(k) {
        Some(Tok::Ident(s)) => Some(s.as_str()),
        _ => None,
    };
    // Index hinter der schließenden Klammer zu `open` an Stelle k
    let closing = |mut k: usize, open: &str, close: &str| {
        let mut depth = 0;
        while k < tokens.len() {
            depth += punct(k, open) as i32 - punct(k, close) as i32;
            k += 1;
            if depth == 0 {
                break;
            }
        }
        k
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if ident(i).is_some_and(|s| s.starts_with(MARK)) || punct(i, ";") {
            i += 1;
            continue;
        }
        // `struct X {`, auch mit Zusatz der Engine davor (`assimilated struct X {`)
        if ident(i + 1) == Some("struct") && punct(i + 3, "{") {
            i += 1;
        }
        if ident(i) == Some("struct") && punct(i + 2, "{") {
            let name = ident(i + 1).unwrap_or_default().to_string();
            let end = closing(i + 2, "{", "}");
            let fields = Parser::new(&tokens[i + 3..end - 1]).fields().map_err(|e| format!("struct {name}: {e}"))?;
            out.push(Item::Struct(name, fields));
            i = end;
            continue;
        }
        let mut j = i;
        while matches!(ident(j), Some("inline" | "static" | "const")) {
            j += 1;
        }
        // Rückgabetyp, optional `<T>` und `&`, dann Name
        let mut k = j + 1;
        if punct(k, "<") {
            k += 3;
        }
        if punct(k, "&") {
            k += 1;
        }
        if ident(j).is_some() && ident(k).is_some() && punct(k + 1, "(") {
            let name = ident(k).unwrap().to_string();
            let body = closing(k + 1, "(", ")");
            if !punct(body, "{") {
                i = body + 1;
                continue;
            }
            let end = closing(body, "{", "}");
            let f = Parser::new(&tokens[j..end]).function().and_then(|f| f.ok_or_else(|| format!("{name}: nur Prototyp")));
            out.push(Item::Func(name, f));
            i = end;
            continue;
        }
        // Alles andere bis zum Semikolon auf oberster Ebene
        let mut end = i;
        while end < tokens.len() && !punct(end, ";") {
            end = if punct(end, "{") { closing(end, "{", "}") } else { end + 1 };
        }
        end = (end + 1).min(tokens.len());
        if j > i || ident(j).is_some_and(is_type) {
            if let Ok(Stmt::Decl { ty, vars, .. }) = Parser::new(&tokens[i..end]).statement() {
                // Texturen deklariert schon die Shader-XML.
                if !is_resource(ty.split('<').next().unwrap_or_default()) {
                    out.extend(vars.into_iter().map(|v| Item::Global(ty.clone(), v)));
                }
            }
        }
        i = end;
    }
    Ok(out)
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
        assert!(matches!(&s[1], Stmt::Expr(Expr::Assign("-=", _, rhs)) if matches!(**rhs, Expr::Unary("-", _))));
        assert!(matches!(&s[4], Stmt::Expr(Expr::Assign("=", _, rhs)) if matches!(**rhs, Expr::Cast(..))));
        assert!(matches!(&s[5], Stmt::Expr(Expr::Assign("=", _, rhs)) if matches!(**rhs, Expr::Binary("&", ..))));
    }

    #[test]
    fn numbers_and_library() {
        let t = lex("1e-06 0.5f 3U .25 6.283185307179586").unwrap();
        assert_eq!(t[0], Tok::Num { text: "1e-06".into(), float: true, unsigned: false });
        assert_eq!(t[2], Tok::Num { text: "3".into(), float: false, unsigned: true });
        assert_eq!(t[3], Tok::Num { text: "0.25".into(), float: true, unsigned: false });
        let lib = lex("float a(float x); float a(float x){ return x; } struct S { float y; }; float3 b(VS_INPUT In, ObjectParameters& object){ return In.position.xyz; } static const float2 uv[2] = { float2(0,1), float2(1,0) };").unwrap();
        let f = library(&lib).unwrap();
        let names: Vec<String> = f
            .iter()
            .map(|x| match x {
                Item::Func(n, _) => format!("fn {n}"),
                Item::Struct(n, f) => format!("struct {n} {}", f[0].name),
                Item::Global(t, d) => format!("{t} {}", d.name),
            })
            .collect();
        assert_eq!(names, ["fn a", "struct S y", "fn b", "float2 uv"]);
        let Item::Func(_, Ok(b)) = &f[2] else { panic!() };
        assert_eq!((b.params[1].ty.as_str(), b.params[1].reference), ("ObjectParameters", true));
    }
}
