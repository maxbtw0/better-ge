//! `t!`: Text der Oberfläche in der eingestellten Sprache, siehe Crate `i18n`.

use proc_macro::{Delimiter, Group, Literal, TokenStream, TokenTree};

/// Alle Platzhalter (`{}`, `{name}`, `{x:.1}`) eines Stringliterals im Quelltext, maskierte Klammern ausgenommen.
/// `None`: Der Text enthält gar keine geschweiften Klammern.
fn placeholders(source: &str) -> Option<Vec<&str>> {
    let b = source.as_bytes();
    let (mut i, mut out, mut braces) = (0, Vec::new(), false);
    while i < b.len() {
        match b[i] {
            // `\u{2026}` ist kein Platzhalter
            b'\\' if b.get(i + 1) == Some(&b'u') => i += source[i..].find('}').unwrap_or(1),
            b'\\' => i += 1,
            b'{' if b.get(i + 1) == Some(&b'{') => (braces, i) = (true, i + 1),
            b'{' => {
                let end = i + source[i..].find('}').unwrap_or(source.len() - i - 1);
                out.push(&source[i..=end]);
                (braces, i) = (true, end);
            }
            b'}' => braces = true,
            _ => {}
        }
        i += 1;
    }
    braces.then_some(out)
}

/// `t!("Save")` ergibt `&'static str`, `t!("{n} object(s) deleted")` und `t!("{} files", n)` ergeben `String` mit der
/// Syntax von `format!`. Ein Zusatz hinter `##` unterscheidet gleiche englische Texte und wird nicht angezeigt.
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    let mut rest = input.into_iter();
    let Some(TokenTree::Literal(text)) = rest.next() else {
        return "::core::compile_error!(\"t! needs a string literal first\")".parse().unwrap();
    };
    let source = text.to_string();
    let args: TokenStream = rest.collect();
    let Some(found) = placeholders(&source) else {
        let mut out: TokenStream = "::i18n::tr".parse().unwrap();
        // Argumente ohne Platzhalter meldet der Compiler als überzählig
        let inner = [TokenTree::Literal(text)].into_iter().collect::<TokenStream>().into_iter().chain(args).collect();
        out.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, inner))]);
        return out;
    };
    // Nur die Werte formatieren, getrennt durch U+001F. Der Text drumherum kommt zur Laufzeit aus der Übersetzung.
    let mut values = Literal::string(&found.join("\u{1f}"));
    values.set_span(text.span());
    let format_args = [TokenTree::Literal(values)].into_iter().collect::<TokenStream>().into_iter().chain(args).collect();
    let mut call: TokenStream = "&::std::format!".parse().unwrap();
    call.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, format_args))]);
    let mut inner: TokenStream = [TokenTree::Literal(text)].into_iter().collect();
    inner.extend(",".parse::<TokenStream>().unwrap());
    inner.extend(call);
    let mut out: TokenStream = "::i18n::fill".parse().unwrap();
    out.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, inner))]);
    out
}
