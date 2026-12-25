//! Python-Text ohne Oberfläche: Tokens fürs Einfärben und die Tipphilfen (Klammern, Einrücken). Positionen sind
//! Byte-Indizes auf Zeichengrenzen.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Comment,
    String,
    Number,
    Keyword,
    Builtin,
    /// Name nach `def` oder `class`.
    Definition,
    Decorator,
    Call,
}

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except",
    "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try",
    "while", "with", "yield",
];
const BUILTINS: &[&str] = &[
    "abs", "all", "any", "bool", "bytes", "callable", "chr", "dict", "dir", "divmod", "enumerate", "filter", "float", "format", "frozenset",
    "getattr", "hasattr", "hash", "hex", "id", "input", "int", "isinstance", "issubclass", "iter", "len", "list", "map", "max", "min", "next",
    "object", "open", "ord", "pow", "print", "property", "range", "repr", "reversed", "round", "self", "set", "setattr", "slice", "sorted",
    "staticmethod", "str", "sum", "super", "tuple", "type", "vars", "zip", "Exception", "RuntimeError", "TypeError", "ValueError",
];
pub const INDENT: &str = "    ";

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Einzufärbende Bereiche in aufsteigender Reihenfolge; dazwischen liegt gewöhnlicher Text.
pub fn tokens(src: &str) -> Vec<(Range<usize>, Kind)> {
    let mut out: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut i = 0;
    let mut definition = false;
    while let Some(c) = src[i..].chars().next() {
        let start = i;
        i += c.len_utf8();
        if c == '#' {
            i = src[start..].find('\n').map_or(src.len(), |n| start + n);
            out.push((start..i, Kind::Comment));
        } else if c == '"' || c == '\'' {
            i = string_end(src, start);
            out.push((start..i, Kind::String));
        } else if c.is_ascii_digit() {
            i = start + src[start..].find(|c: char| !is_word(c) && c != '.').unwrap_or(src.len() - start);
            out.push((start..i, Kind::Number));
        } else if c == '@' && src[..start].rsplit('\n').next().unwrap_or_default().trim().is_empty() {
            i += src[i..].find(|c: char| !is_word(c) && c != '.').unwrap_or(src.len() - i);
            out.push((start..i, Kind::Decorator));
        } else if is_word(c) {
            i = start + src[start..].find(|c: char| !is_word(c)).unwrap_or(src.len() - start);
            let word = &src[start..i];
            let next = src[i..].chars().next();
            if matches!(next, Some('"' | '\'')) && word.len() <= 2 && word.chars().all(|c| "rbfuRBFU".contains(c)) {
                i = string_end(src, i);
                out.push((start..i, Kind::String));
                continue;
            }
            let member = src[..start].trim_end_matches([' ', '\t']).ends_with('.');
            let kind = if std::mem::take(&mut definition) {
                Some(Kind::Definition)
            } else if !member && KEYWORDS.contains(&word) {
                definition = matches!(word, "def" | "class");
                Some(Kind::Keyword)
            } else if !member && BUILTINS.contains(&word) {
                Some(Kind::Builtin)
            } else {
                (next == Some('(')).then_some(Kind::Call)
            };
            out.extend(kind.map(|k| (start..i, k)));
        }
    }
    out
}

/// Ende des Strings, dessen Anführungszeichen bei `start` steht (ohne Ende: Zeilenende bzw. Textende).
fn string_end(src: &str, start: usize) -> usize {
    let quote = &src[start..start + 1];
    let triple = src[start..].starts_with(&quote.repeat(3));
    let quote = if triple { quote.repeat(3) } else { quote.to_string() };
    let mut i = start + quote.len();
    while let Some(c) = src[i..].chars().next() {
        if src[i..].starts_with(&quote) {
            return i + quote.len();
        }
        if c == '\n' && !triple {
            return i;
        }
        i += c.len_utf8();
        if c == '\\' {
            i += src[i..].chars().next().map_or(0, char::len_utf8);
        }
    }
    src.len()
}

/// Steht `at` in einem String oder Kommentar?
pub fn in_text(src: &str, at: usize) -> bool {
    tokens(src).into_iter().take_while(|(r, _)| r.start < at).any(|(r, kind)| match kind {
        Kind::Comment => at <= r.end,
        // Hinter einem offenen String (Zeilenende) gehört die Stelle noch dazu.
        Kind::String => at < r.end || (at == r.end && !closed(&src[r])),
        _ => false,
    })
}

fn closed(string: &str) -> bool {
    let s = string.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    string_end(&format!("{s}\n\0"), 0) == s.len() && s.len() > 1 && s.ends_with(['"', '\'']) && {
        let q = &s[..1];
        !s.starts_with(&q.repeat(3)) || (s.len() >= 6 && s.ends_with(&q.repeat(3)))
    }
}

/// Text mit Auswahl: `anchor` bleibt beim Markieren stehen, `head` ist der Cursor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edit {
    pub text: String,
    pub anchor: usize,
    pub head: usize,
}

impl Edit {
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn set(&mut self, at: usize) {
        (self.anchor, self.head) = (at, at);
    }

    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        self.text.replace_range(range.clone(), with);
        self.set(range.start + with.len());
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    /// Eingegebener Text: setzt Gegenklammern und Anführungszeichen, umschließt eine Auswahl und überspringt ein schon
    /// vorhandenes schließendes Zeichen.
    pub fn insert(&mut self, typed: &str) {
        let sel = self.selection();
        let mut chars = typed.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return self.replace(sel, typed) };
        let close = match c {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '"' | '\'' => c,
            _ => '\0',
        };
        if !sel.is_empty() {
            if close == '\0' {
                return self.replace(sel, typed);
            }
            self.text.insert(sel.end, close);
            self.text.insert(sel.start, c);
            (self.anchor, self.head) = (sel.start + 1, sel.end + 1);
            return;
        }
        let at = sel.start;
        let next = self.text[at..].chars().next();
        let before = &self.text[..at];
        let quote = close == c;
        if next == Some(c) && (")]}".contains(c) || (quote && !before.ends_with('\\') && self.closes_here(at))) {
            return self.set(at + 1);
        }
        let free = next.is_none_or(|n| n.is_whitespace() || ")]},:;".contains(n));
        let pair = close != '\0' && free && if quote {
            let word: String = before.chars().rev().take_while(|&c| is_word(c)).collect();
            let prefix = word.len() <= 2 && word.chars().all(|c| "rbfuRBFU".contains(c));
            if before.ends_with(&typed.repeat(2)) && !before.ends_with(&typed.repeat(3)) && !in_text(before, at) {
                // Drittes Anführungszeichen: mehrzeiliger String
                self.replace(sel, &typed.repeat(4));
                return self.set(at + 1);
            }
            prefix && !in_text(&self.text, at)
        } else {
            !in_text(&self.text, at)
        };
        self.replace(sel, typed);
        if pair {
            self.text.insert(at + 1, close);
        }
    }

    /// Schließt das Anführungszeichen bei `at` einen String (statt einen neuen zu beginnen)?
    fn closes_here(&self, at: usize) -> bool {
        tokens(&self.text).iter().any(|(r, k)| *k == Kind::String && r.start < at && at < r.end && (at + 3 >= r.end))
    }

    /// Neue Zeile mit passender Einrückung; zwischen Klammern rückt die schließende in eine eigene Zeile.
    pub fn enter(&mut self) {
        let sel = self.selection();
        let line = &self.text[self.line_start(sel.start)..sel.start];
        let mut indent: String = line.chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
        let outer = indent.clone();
        let code = strip_comment(line);
        let opened = code.ends_with(['(', '[', '{']);
        let first = code.split(|c: char| !is_word(c)).find(|w| !w.is_empty()).unwrap_or_default();
        if opened || code.ends_with(':') {
            indent += INDENT;
        } else if matches!(first, "return" | "pass" | "break" | "continue" | "raise") && !code.ends_with([',', '\\']) && balanced(code) {
            indent.truncate(indent.len().saturating_sub(INDENT.len()));
        }
        let split = opened && self.text[sel.end..].starts_with([')', ']', '}']);
        self.replace(sel, &format!("\n{indent}"));
        if split {
            self.text.insert_str(self.head, &format!("\n{outer}"));
        }
    }

    /// Tab: bis zur nächsten Einrückstufe bzw. alle markierten Zeilen einrücken; `back` rückt aus.
    pub fn tab(&mut self, back: bool) {
        let sel = self.selection();
        if !back && !self.text[sel.clone()].contains('\n') {
            let column = self.text[self.line_start(sel.start)..sel.start].chars().count();
            return self.replace(sel, &" ".repeat(INDENT.len() - column % INDENT.len()));
        }
        // Eine Auswahl bis zum Zeilenanfang nimmt diese Zeile nicht mit.
        let last = if sel.end > sel.start && self.text[..sel.end].ends_with('\n') { sel.end - 1 } else { sel.end };
        let mut starts = vec![self.line_start(sel.start)];
        starts.extend(self.text[sel.start..last].match_indices('\n').map(|(i, _)| sel.start + i + 1));
        for at in starts.into_iter().rev() {
            if back {
                let rest = &self.text[at..];
                let n = if rest.starts_with('\t') { 1 } else { rest.bytes().take(INDENT.len()).take_while(|&b| b == b' ').count() };
                self.text.replace_range(at..at + n, "");
                for p in [&mut self.anchor, &mut self.head] {
                    *p -= p.saturating_sub(at).min(n);
                }
            } else if !matches!(self.text[at..].chars().next(), None | Some('\n')) {
                self.text.insert_str(at, INDENT);
                for p in [&mut self.anchor, &mut self.head] {
                    *p += if *p > at { INDENT.len() } else { 0 };
                }
            }
        }
    }

    /// Rücktaste: leeres Klammerpaar bzw. eine Einrückstufe. `false` = gewöhnliches Löschen.
    pub fn backspace(&mut self) -> bool {
        let sel = self.selection();
        if !sel.is_empty() {
            return false;
        }
        let at = sel.start;
        let (before, after) = self.text.split_at(at);
        if [("(", ")"), ("[", "]"), ("{", "}"), ("\"", "\""), ("'", "'")].iter().any(|(a, b)| before.ends_with(a) && after.starts_with(b)) {
            // Bei """ und "a"|"b" nur ein Zeichen löschen.
            let quote = after.starts_with(['"', '\'']);
            if !quote || !before[..at - 1].ends_with(&after[..1]) && !in_text(before, at - 1) {
                self.replace(at - 1..at + 1, "");
                return true;
            }
        }
        let line = &before[self.line_start(at)..];
        if line.is_empty() || line.contains(|c| c != ' ') {
            return false;
        }
        let n = (line.len() - 1) % INDENT.len() + 1;
        self.replace(at - n..at, "");
        true
    }
}

fn strip_comment(line: &str) -> &str {
    let end = tokens(line).into_iter().find(|(_, k)| *k == Kind::Comment).map_or(line.len(), |(r, _)| r.start);
    line[..end].trim_end()
}

fn balanced(code: &str) -> bool {
    code.matches(['(', '[', '{']).count() == code.matches([')', ']', '}']).count()
}

pub fn to_byte(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(i, _)| i)
}

pub fn to_char(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

/// Bereich eines Syntaxfehlers, mindestens ein Zeichen lang, soweit die Zeile eins hat.
pub fn error_range(text: &str, e: &scripting::editor::SyntaxError) -> Range<usize> {
    let line_at = |n: usize| if n <= 1 { 0 } else { text.match_indices('\n').nth(n - 2).map_or(text.len(), |(i, _)| i + 1) };
    let begin = line_at(e.line);
    let line = text[begin..].split('\n').next().unwrap_or_default();
    let start = to_byte(line, e.column - 1);
    let mut end = if e.end_line > e.line { line.len() } else { to_byte(line, e.end_column.saturating_sub(1)) };
    if end <= start {
        end = start + line[start..].chars().next().map_or(0, char::len_utf8);
    }
    begin + start..begin + end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` = Cursor, `<`…`|` = Auswahl.
    fn at(s: &str) -> Edit {
        let head = s.replace('<', "").find('|').unwrap();
        let anchor = s.find('<').unwrap_or(head);
        Edit { text: s.replace(['<', '|'], ""), anchor, head }
    }

    fn show(e: &Edit) -> String {
        let mut s = e.text.clone();
        s.insert(e.head, '|');
        if e.anchor < e.head {
            s.insert(e.anchor, '<');
        }
        s
    }

    fn typed(s: &str, keys: &str) -> String {
        let mut e = at(s);
        keys.chars().for_each(|c| e.insert(&c.to_string()));
        show(&e)
    }

    #[test]
    fn brackets_and_quotes_get_their_partner() {
        assert_eq!(typed("print|", "("), "print(|)");
        assert_eq!(typed("|", "([{"), "([{|}])");
        assert_eq!(typed("print|", "(1)"), "print(1)|", "Gegenklammer wird übersprungen");
        assert_eq!(typed("|name", "("), "(|name", "vor einem Wort nicht");
        assert_eq!(typed("<ab|c", "("), "(<ab|)c", "Auswahl umschließen");
        assert_eq!(typed("x = |", "'a'"), "x = 'a'|");
        assert_eq!(typed("x = f|", "\""), "x = f\"|\"");
        assert_eq!(typed("x = |", "\"\"\""), "x = \"\"\"|\"\"\"");
        assert_eq!(typed("# geht|", "'("), "# geht'(|", "nicht im Kommentar");
        assert_eq!(typed("x = 'a|'", "("), "x = 'a(|'");
        assert_eq!(typed("ö = |", "("), "ö = (|)");
    }

    #[test]
    fn enter_keeps_and_changes_the_indent() {
        let enter = |s: &str| {
            let mut e = at(s);
            e.enter();
            show(&e)
        };
        assert_eq!(enter("if x:|"), "if x:\n    |");
        assert_eq!(enter("    a = 1|"), "    a = 1\n    |");
        assert_eq!(enter("if x:  # so|"), "if x:  # so\n    |");
        assert_eq!(enter("    f(|)"), "    f(\n        |\n    )");
        assert_eq!(enter("        return x|"), "        return x\n    |");
        assert_eq!(enter("    return f(a,|"), "    return f(a,\n    |");
    }

    #[test]
    fn tab_and_backspace_work_in_steps() {
        let tab = |s: &str, back| {
            let mut e = at(s);
            e.tab(back);
            show(&e)
        };
        assert_eq!(tab("ab|", false), "ab  |");
        assert_eq!(tab("<a\n\nb|", false), "<    a\n\n    b|");
        assert_eq!(tab("    <a\n  b|", true), "<a\nb|");
        assert_eq!(tab("  |  a", true), "|a");
        let back = |s: &str| {
            let mut e = at(s);
            e.backspace().then(|| show(&e))
        };
        assert_eq!(back("f(|)").as_deref(), Some("f|"));
        assert_eq!(back("x = '|'").as_deref(), Some("x = |"));
        assert_eq!(back("      |x").as_deref(), Some("    |x"));
        assert_eq!(back("ab|"), None);
        assert_eq!(back("'a'|'b'"), None);
    }

    #[test]
    fn tokens_cover_python() {
        let src = "@dec\ndef f(x):  # ä 'k'\n    return rf\"\"\"a\n'\"\"\" + str(x.str) + g(1.5)";
        let found: Vec<(&str, Kind)> = tokens(src).into_iter().map(|(r, k)| (&src[r], k)).collect();
        use Kind::*;
        assert_eq!(
            found,
            [("@dec", Decorator), ("def", Keyword), ("f", Definition), ("# ä 'k'", Comment), ("return", Keyword), ("rf\"\"\"a\n'\"\"\"", String), ("str", Builtin), ("g", Call), ("1.5", Number)]
        );
        // unfertiger Code darf nichts zum Absturz bringen
        for s in ["'", "\"\"\"", "'\\", "f'", "# ", "@", "1", "'\\ö"] {
            tokens(s);
            in_text(s, s.len());
        }
        assert!(in_text("x = 'ab", 7) && !in_text("x = 'ab'", 8) && in_text("# a", 3) && !in_text("# a\n", 4));
    }

    #[test]
    fn syntax_errors_mark_a_visible_place() {
        let mark = |src: &str| scripting::editor::check_syntax(src).map(|e| src[error_range(src, &e)].to_string());
        assert_eq!(mark("ok = 1\nä = = 2\n").as_deref(), Some("="));
        assert_eq!(mark("ok = 1"), None);
        for src in ["if x\n", "(", "'", "def", "  x", "x = (\n\n"] {
            assert!(mark(src).is_some(), "{src:?}");
        }
    }
}
