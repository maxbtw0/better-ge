//! Hält Quelltext und Sprachdateien zusammen: Jeder Text aus `t!`/`tn!` ist übersetzt, keine Übersetzung ist verwaist.

use std::collections::BTreeSet;
use std::path::Path;

use i18n::{placeholders, t, Language};
use syn::visit::Visit;

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Sammelt das erste Literal jedes `t!(…)` und `tn!(…)`, auch innerhalb anderer Makros.
fn collect(tokens: proc_macro2::TokenStream, out: &mut BTreeSet<String>) {
    use proc_macro2::TokenTree::{Group, Ident, Punct};
    let list: Vec<_> = tokens.into_iter().collect();
    for (i, t) in list.iter().enumerate() {
        if let Group(g) = t {
            collect(g.stream(), out);
        }
        if let (Ident(name), Some(Punct(bang)), Some(Group(args))) = (t, list.get(i + 1), list.get(i + 2)) {
            if (name == "t" || name == "tn") && bang.as_char() == '!' {
                if let Some(Ok(text)) = args.stream().into_iter().next().map(|l| syn::parse2::<syn::LitStr>(l.into())) {
                    out.insert(text.value());
                }
            }
        }
    }
}

/// Texte des ausgelieferten Codes, ohne Testmodule.
struct Texts(BTreeSet<String>);

impl Visit<'_> for Texts {
    fn visit_item(&mut self, item: &syn::Item) {
        let test = |attrs: &[syn::Attribute]| attrs.iter().any(|a| quote::quote!(#a).to_string().replace(' ', "") == "#[cfg(test)]");
        match item {
            syn::Item::Mod(m) if test(&m.attrs) => {}
            syn::Item::Mod(m) if m.content.is_some() => syn::visit::visit_item(self, item),
            syn::Item::Mod(_) => {}
            other => collect(quote::quote!(#other), &mut self.0),
        }
    }
}

fn source_texts() -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut texts = Texts(BTreeSet::new());
    for c in std::fs::read_dir(crates).unwrap().flatten() {
        let name = c.file_name();
        if name == "i18n" || name == "i18n_macros" || !c.path().join("src").is_dir() {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&c.path().join("src"), &mut files);
        for f in files.iter().filter(|f| f.file_name().is_some_and(|n| n != "tests.rs")) {
            let source = std::fs::read_to_string(f).unwrap();
            texts.visit_file(&syn::parse_file(&source).unwrap_or_else(|e| panic!("{}: {e}", f.display())));
        }
    }
    assert!(texts.0.len() > 1000, "nur {} Texte gefunden", texts.0.len());
    texts.0
}

#[test]
fn every_text_is_translated() {
    let used = source_texts();
    let mut problems = Vec::new();
    for language in Language::ALL {
        let Some(texts) = language.texts() else { continue };
        let name = language.code();
        problems.extend(used.iter().filter(|t| !texts.contains_key(*t)).map(|t| format!("{name}: Übersetzung fehlt: {t:?}")));
        problems.extend(texts.keys().filter(|t| !used.contains(*t)).map(|t| format!("{name}: wird nicht mehr verwendet: {t:?}")));
        for (source, text) in texts {
            let (mut a, mut b) = (placeholders(source), placeholders(text));
            a.sort_unstable();
            b.sort_unstable();
            if a != b {
                problems.push(format!("{name}: Platzhalter {a:?} statt {b:?}: {source:?}"));
            }
            if text.is_empty() || text.contains("##") {
                problems.push(format!("{name}: ungültige Übersetzung: {source:?}"));
            }
        }
    }
    problems.sort();
    assert!(problems.is_empty(), "{} Problem(e) in crates/i18n/locales:\n{}", problems.len(), problems.join("\n"));
}

/// Im Quelltext steht Englisch, abgesehen von Eigennamen in “…”.
#[test]
fn source_texts_are_english() {
    let german: Vec<String> = source_texts()
        .into_iter()
        .filter(|t| t.split('“').enumerate().any(|(i, p)| (if i == 0 { p } else { p.split_once('”').map_or(p, |x| x.1) }).contains(['ä', 'ö', 'ü', 'Ä', 'Ö', 'Ü', 'ß', '„'])))
        .collect();
    assert!(german.is_empty(), "{german:#?}");
}

#[test]
fn macro_formats_like_format() {
    let (x, name) = (1.25, "a");
    assert_eq!(t!("{x:.1} m, {{{name}}} {}{}", 1 + 1, "\u{2026}"), format!("{x:.1} m, {{{name}}} {}{}", 1 + 1, "\u{2026}"));
    assert_eq!(t!("only text \u{2026}"), "only text …");
    let w = 6;
    assert_eq!(t!("{:>w$}|{:?}", 3, "q"), "     3|\"q\"");
}
