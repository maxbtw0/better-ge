//! Präprozessor der GSL-Übersetzung: `#if`/`#define`/`#include`, objekt- und funktionsartige Makros sowie die
//! Einfüge-Direktiven des eigenen Basisshaders (`shaders/base.gsl`):
//!
//! * `@inject POSITION` – CodeInjection als Anweisungen (mit Marken für Meldungen)
//! * `@insert POSITION` – CodeInjection roh (Strukturfelder, Deklarationen)
//! * `@stage shared|vertex|fragment` – Abschnitt des Quelltexts
//!
//! Nach dem ersten Durchlauf sind die gefüllten Einfügepunkte bekannt; der zweite setzt dafür `HAS_<POSITION>`.
use super::syntax::{self, lex, Tok, MARK};
use assets::shader_xml;
use std::collections::{BTreeSet, HashMap};

/// Konstanten, gegen die Shader in `#if` vergleichen. `GPU_PROFILE` = hoch, `GEOMETRY_TYPE` = gewöhnliches Mesh.
const CONSTANTS: [(&str, i64); 13] = [
    ("GPU_PROFILE_LOW", 0),
    ("GPU_PROFILE_MEDIUM", 1),
    ("GPU_PROFILE_HIGH", 2),
    ("GPU_PROFILE_VERY_HIGH", 3),
    ("GPU_PROFILE", 2),
    ("GEOMETRY_DEFAULT", 0),
    ("GEOMETRY_FOLIAGE", 1),
    ("GEOMETRY_TERRAIN", 2),
    ("GEOMETRY_TERRAIN_DETAIL", 3),
    ("GEOMETRY_FILL_PLANE", 4),
    ("GEOMETRY_PARTICLE_SYSTEM", 5),
    ("GEOMETRY_TYRE_TRACK", 6),
    ("GEOMETRY_TYPE", 0),
];

#[derive(Clone, Debug)]
struct Macro {
    params: Option<Vec<String>>,
    body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Shared,
    Vertex,
    Fragment,
}

pub struct Pre<'a> {
    macros: HashMap<String, Macro>,
    read: &'a dyn Fn(&str) -> Result<String, String>,
    inject: &'a dyn Fn(&str) -> String,
    depth: usize,
    /// Vom Basisshader vorgesehene Einfügepunkte.
    pub asked: BTreeSet<String>,
    /// Einfügepunkte mit aktivem Code.
    pub filled: BTreeSet<String>,
    /// Vom Shader selbst (nicht von der Engine) gesetzte Defines.
    pub own: BTreeSet<String>,
    /// Abschnitte des Ergebnisses.
    pub out: Vec<(Stage, String)>,
}

impl<'a> Pre<'a> {
    pub fn new(read: &'a dyn Fn(&str) -> Result<String, String>, inject: &'a dyn Fn(&str) -> String) -> Self {
        Pre { macros: HashMap::new(), read, inject, depth: 0, asked: BTreeSet::new(), filled: BTreeSet::new(), own: BTreeSet::new(), out: vec![(Stage::Shared, String::new())] }
    }

    pub fn define(&mut self, name: &str) {
        self.macros.insert(name.into(), Macro { params: None, body: String::new() });
    }

    pub fn defined(&self, name: &str) -> bool {
        self.macros.contains_key(name)
    }

    fn text(&mut self) -> &mut String {
        &mut self.out.last_mut().unwrap().1
    }

    /// Code auswerten; aktive Zeilen landen in [`Self::out`].
    pub fn run(&mut self, code: &str) -> Result<(), String> {
        let code = shader_xml::strip_comments(code).replace("\\\r\n", " ").replace("\\\n", " ");
        // (aktiv, Zweig genommen, Eltern aktiv)
        let mut stack: Vec<(bool, bool, bool)> = Vec::new();
        let mut lines = code.lines();
        while let Some(line) = lines.next() {
            let active = stack.last().is_none_or(|s| s.0);
            let l = line.trim();
            if let Some(d) = l.strip_prefix('@') {
                if active {
                    self.directive(d)?;
                }
                continue;
            }
            let Some(d) = l.strip_prefix('#') else {
                if active {
                    let mut line = line.to_string();
                    // Argumente eines Makros können über mehrere Zeilen gehen.
                    while self.open_call(&line) {
                        let Some(next) = lines.next() else { break };
                        line.push(' ');
                        line += next;
                    }
                    let x = self.expand(&line, &mut Vec::new())?;
                    self.text().push_str(&x);
                    self.text().push('\n');
                }
                continue;
            };
            let d = d.trim_start();
            let n = d.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(d.len());
            let (kw, rest) = (&d[..n], d[n..].trim());
            match kw {
                "if" | "ifdef" | "ifndef" => {
                    let c = active
                        && match kw {
                            "ifdef" => self.defined(rest),
                            "ifndef" => !self.defined(rest),
                            _ => self.condition(rest)?,
                        };
                    stack.push((active && c, c, active));
                }
                "elif" => {
                    let top = *stack.last().ok_or(t!("#elif without #if"))?;
                    let c = !top.1 && top.2 && self.condition(rest)?;
                    let t = stack.last_mut().unwrap();
                    t.0 = t.2 && c;
                    t.1 |= c;
                }
                "else" => {
                    let t = stack.last_mut().ok_or(t!("#else without #if"))?;
                    t.0 = t.2 && !t.1;
                    t.1 = true;
                }
                "endif" => {
                    stack.pop().ok_or(t!("#endif without #if"))?;
                }
                _ if !active => {}
                "define" => self.add_macro(rest)?,
                "undef" => {
                    self.macros.remove(rest);
                    self.own.remove(rest);
                }
                "include" => {
                    if self.depth > 8 {
                        return Err(t!("Includes nested too deeply").into());
                    }
                    if rest.starts_with('<') {
                        return Err(t!("Include {rest} exists only encrypted in the engine"));
                    }
                    let path = rest.trim_matches('"');
                    let text = (self.read)(path)?;
                    self.depth += 1;
                    let r = self.run(&text);
                    self.depth -= 1;
                    r.map_err(|e| format!("{path}: {e}"))?;
                }
                "pragma" | "line" | "" => {}
                _ => return Err(t!("Directive #{kw} not supported")),
            }
        }
        Ok(())
    }

    fn directive(&mut self, d: &str) -> Result<(), String> {
        let (kw, name) = d.split_once(' ').unwrap_or((d, ""));
        let name = name.trim();
        match kw {
            "stage" => {
                let stage = match name {
                    "vertex" => Stage::Vertex,
                    "fragment" => Stage::Fragment,
                    _ => Stage::Shared,
                };
                self.out.push((stage, String::new()));
            }
            "inject" | "insert" => {
                self.asked.insert(name.to_string());
                let code = (self.inject)(name);
                if code.trim().is_empty() {
                    return Ok(());
                }
                let mark = kw == "inject";
                if mark {
                    *self.text() += &format!("\n{MARK}{name}\n");
                }
                let before = self.text().len();
                self.run(&code).map_err(|e| format!("{name}: {e}"))?;
                if !self.text()[before..].trim().is_empty() {
                    self.filled.insert(name.to_string());
                }
                if mark {
                    *self.text() += &format!("\n{MARK}\n");
                }
            }
            _ => return Err(t!("Directive @{kw}")),
        }
        Ok(())
    }

    fn add_macro(&mut self, rest: &str) -> Result<(), String> {
        let n = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
        let (name, value) = rest.split_at(n);
        if name.is_empty() {
            return Err(format!("#define {rest}"));
        }
        let m = match value.strip_prefix('(') {
            Some(v) => {
                let (args, body) = v.split_once(')').ok_or_else(|| t!("#define {name}: ')' missing"))?;
                let params = args.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
                Macro { params: Some(params), body: body.trim().into() }
            }
            None => Macro { params: None, body: value.trim().into() },
        };
        self.macros.insert(name.into(), m);
        self.own.insert(name.into());
        Ok(())
    }

    /// Die Zeile endet innerhalb der Argumente eines funktionsartigen Makros.
    fn open_call(&self, line: &str) -> bool {
        words(line).any(|(s, e)| {
            self.macros.get(&line[s..e]).is_some_and(|m| m.params.is_some())
                && line[e..].trim_start().starts_with('(')
                && arguments(&line[e..]).is_none()
        })
    }

    /// Makros ersetzen. `active`: gerade ersetzte Makros (keine Rekursion, wie in C).
    fn expand(&self, line: &str, active: &mut Vec<String>) -> Result<String, String> {
        let mut out = String::with_capacity(line.len());
        let mut at = 0;
        for (s, e) in words(line) {
            if s < at {
                continue;
            }
            let word = &line[s..e];
            let Some(m) = self.macros.get(word).filter(|_| !active.iter().any(|a| a == word)) else { continue };
            let (body, end) = match &m.params {
                // Reine Schalter bleiben stehen (`#define CUSTOM_PARALLAX`).
                None if m.body.is_empty() => continue,
                None => (m.body.clone(), e),
                Some(params) => {
                    let Some((args, len)) = arguments(&line[e..]) else { continue };
                    if args.len() != params.len() {
                        return Err(t!("Macro {word} with {} arguments", args.len()));
                    }
                    let args = args.iter().map(|a| self.expand(a, active)).collect::<Result<Vec<_>, _>>()?;
                    let mut body = String::new();
                    let mut k = 0;
                    for (a, b) in words(&m.body) {
                        body += &m.body[k..a];
                        let w = &m.body[a..b];
                        body += params.iter().position(|p| p == w).map_or(w, |i| args[i].trim());
                        k = b;
                    }
                    body += &m.body[k..];
                    (body.replace("##", ""), e + len)
                }
            };
            out += &line[at..s];
            active.push(word.into());
            out += &self.expand(&body, active)?;
            active.pop();
            at = end;
        }
        out += &line[at..];
        Ok(out)
    }

    fn condition(&self, expr: &str) -> Result<bool, String> {
        let t = lex(expr)?;
        let mut c = Cond { t: &t, i: 0, pre: self };
        let v = c.level(0)?;
        if c.i != t.len() {
            return Err(format!("#if {expr}"));
        }
        Ok(v.0 != 0)
    }
}

/// Bezeichner einer Zeile als Bytebereiche (nicht innerhalb von Zahlen wie `1e5` oder `2DArray`).
pub(super) fn words(line: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let b = line.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < b.len() {
            let c = b[i];
            if !(c.is_ascii_alphanumeric() || c == b'_') {
                i += 1;
                continue;
            }
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            if !c.is_ascii_digit() {
                return Some((s, i));
            }
        }
        None
    })
}

/// Makro-Argumente hinter dem Namen: (Argumente, Länge einschließlich Klammern).
fn arguments(s: &str) -> Option<(Vec<String>, usize)> {
    let lead = s.len() - s.trim_start().len();
    if !s[lead..].starts_with('(') {
        return None;
    }
    let mut depth = 0;
    let mut args = vec![String::new()];
    for (i, c) in s.char_indices().skip_while(|(i, _)| *i < lead) {
        match c {
            '(' | '[' => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' | ']' => {
                depth -= 1;
                if depth == 0 {
                    if args.len() == 1 && args[0].trim().is_empty() {
                        args.clear();
                    }
                    return Some((args, i + 1));
                }
            }
            ',' if depth == 1 => {
                args.push(String::new());
                continue;
            }
            _ => {}
        }
        args.last_mut().unwrap().push(c);
    }
    None
}

/// `#if`-Ausdrücke. Wert und – falls unbekannt – der Name des Bezeichners, der als 0 zählt.
struct Cond<'a> {
    t: &'a [Tok],
    i: usize,
    pre: &'a Pre<'a>,
}

type Value = (i64, Option<String>);

impl Cond<'_> {
    fn punct(&mut self, list: &[&'static str]) -> Option<&'static str> {
        let p = list.iter().find(|p| matches!(self.t.get(self.i), Some(Tok::Punct(q)) if q == *p))?;
        self.i += 1;
        Some(p)
    }

    fn level(&mut self, n: usize) -> Result<Value, String> {
        const OPS: [&[&str]; 6] =
            [&["||"], &["&&"], &["==", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "/", "%"]];
        if n == OPS.len() {
            return self.unary();
        }
        let mut a = self.level(n + 1)?;
        while let Some(op) = self.punct(OPS[n]) {
            let b = self.level(n + 1)?;
            // `X_TYPE == X_NEW` mit zwei unbekannten Namen wäre 0 == 0, also immer wahr.
            if let (2..=3, Some(x), Some(y)) = (n, &a.1, &b.1) {
                return Err(t!("#if compares the unknown constants {x} and {y}"));
            }
            let (x, y) = (a.0, b.0);
            let v = match op {
                "||" => (x != 0 || y != 0) as i64,
                "&&" => (x != 0 && y != 0) as i64,
                "==" => (x == y) as i64,
                "!=" => (x != y) as i64,
                "<=" => (x <= y) as i64,
                ">=" => (x >= y) as i64,
                "<" => (x < y) as i64,
                ">" => (x > y) as i64,
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => x.checked_div(y).ok_or(t!("#if: division by 0"))?,
                _ => x.checked_rem(y).ok_or(t!("#if: division by 0"))?,
            };
            a = (v, None);
        }
        Ok(a)
    }

    fn unary(&mut self) -> Result<Value, String> {
        if self.punct(&["!"]).is_some() {
            return Ok(((self.unary()?.0 == 0) as i64, None));
        }
        if self.punct(&["-"]).is_some() {
            return Ok((-self.unary()?.0, None));
        }
        if self.punct(&["("]).is_some() {
            let v = self.level(0)?;
            self.punct(&[")"]).ok_or(t!("')' missing"))?;
            return Ok(v);
        }
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        match t {
            Some(Tok::Ident(s)) if s == "defined" => {
                let paren = self.punct(&["("]).is_some();
                let Some(Tok::Ident(name)) = self.t.get(self.i).cloned() else { return Err(t!("defined without a name").into()) };
                self.i += 1;
                if paren {
                    self.punct(&[")"]).ok_or(t!("')' missing"))?;
                }
                Ok((self.pre.defined(&name) as i64, None))
            }
            Some(Tok::Ident(s)) => {
                if let Some(m) = self.pre.macros.get(&s).filter(|m| m.params.is_none() && !m.body.is_empty() && m.body != s) {
                    let t = syntax::lex(&m.body)?;
                    let mut c = Cond { t: &t, i: 0, pre: self.pre };
                    return c.level(0);
                }
                match CONSTANTS.iter().find(|c| c.0 == s) {
                    Some(c) => Ok((c.1, None)),
                    None => Ok((0, Some(s))),
                }
            }
            Some(Tok::Num { text, .. }) => Ok((text.parse::<f64>().map_err(|_| t!("Number {text}"))? as i64, None)),
            _ => Err(t!("#if expression incomplete").into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code: &str) -> Result<String, String> {
        let mut p = Pre::new(&|_| Err("kein Include".into()), &|_| String::new());
        p.define("ON");
        p.run(code)?;
        Ok(p.out.concat_text())
    }

    trait Concat {
        fn concat_text(&self) -> String;
    }
    impl Concat for Vec<(Stage, String)> {
        fn concat_text(&self) -> String {
            self.iter().map(|x| x.1.as_str()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
        }
    }

    #[test]
    fn macros_with_arguments_and_conditions() {
        assert_eq!(run("#define SQ(x) ((x)*(x))\n#define A 2\n#define B A\nSQ(B+f(1,2)) 2DArray").unwrap(), "((2+f(1,2))*(2+f(1,2))) 2DArray");
        assert_eq!(run("#define ADD(a,b) a+b\nADD(1,\n 2);").unwrap(), "1+2;");
        assert_eq!(run("#define X X\nX ON").unwrap(), "X ON");
        assert_eq!(run("#if GPU_PROFILE >= GPU_PROFILE_HIGH && defined(ON) && !defined OFF\nja\n#else\nnein\n#endif").unwrap(), "ja");
        assert_eq!(run("#define Q 3\n#if Q*2 == 6\nja\n#elif 1\nnein\n#endif").unwrap(), "ja");
    }

    /// Früher galt jeder unbekannte Name als 0: ein normales Mesh landete im Foliage-Zweig.
    #[test]
    fn geometry_type_is_a_plain_mesh() {
        assert_eq!(run("#if GEOMETRY_TYPE == GEOMETRY_FOLIAGE\nfoliage\n#else\nmesh\n#endif").unwrap(), "mesh");
        assert!(run("#if NEW_TYPE == NEW_VALUE\n#endif").unwrap_err().contains("NEW_VALUE"));
        assert_eq!(run("#if TERRAIN_QUALITY < 2\nja\n#endif").unwrap(), "ja");
    }
}
