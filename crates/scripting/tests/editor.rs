//! Syntaxprüfung und Vervollständigung des Script Editors.
use scripting::editor::{check_syntax, complete};

fn names(source: &str) -> Vec<String> {
    complete(source, source.len()).into_iter().map(|c| c.name).collect()
}

fn has(source: &str, name: &str) -> bool {
    names(source).iter().any(|n| n == name)
}

#[test]
fn syntax_errors_carry_their_position() {
    assert_eq!(check_syntax("import betterGE as ge\nprint(ge.getSelected())\n"), None);
    assert_eq!(check_syntax(""), None);
    let e = check_syntax("x = 1\nif x\n    pass\n").unwrap();
    assert_eq!(e.line, 2, "{e:?}");
    assert!(check_syntax("print((1, 2)\n").is_some());
    assert_eq!(check_syntax("x = 1\nreturn x\n").unwrap().line, 2, "auch Fehler nach dem Parsen");
    assert!(check_syntax("a\0b").is_some());
}

#[test]
fn builtin_scripts_are_valid() {
    for s in scripting::builtin_scripts() {
        assert_eq!(check_syntax(&s.source), None, "{}", s.name);
    }
}

#[test]
fn completes_api_modules_and_windows() {
    let ge = "import betterGE as ge\n";
    assert!(has(&format!("{ge}ge.getSel"), "getSelected"));
    assert!(has(&format!("{ge}for n in ge."), "getSelected"));
    assert!(!has(&format!("{ge}ge."), "_uiWindow"));
    let c = complete("import betterGE as ge\nge.setTransl", 34);
    assert!(c.iter().any(|c| c.name == "setTranslation" && c.kind == "function" && c.detail == "(n, x, y, z)"), "{c:?}");
    assert!(has(&format!("{ge}ge.set"), "setAttribute") && !has(&format!("{ge}ge.set"), "set_attribute"), "alte Schreibweise nicht vorschlagen");
    assert!(has("import math\nmath.sq", "sqrt"));
    assert!(has("from betterGE import getSe", "getSelected"));
    assert!(has("import bett", "betterGE"));
    let window = format!("{ge}win = ge.Window('A')\nrow = win.row()\nf = row.number('X')\n");
    assert!(has(&format!("{window}win."), "footer"));
    assert!(has(&format!("{window}row.che"), "checkbox"));
    assert!(has(&format!("{window}f.get"), "getValue") && !has(&format!("{window}f."), "footer"));
    assert!(has("t = 'abc'\nt.up", "upper"));
}

#[test]
fn completes_own_names_keywords_and_builtins() {
    let src = "def meineFunktion(höhe):\n    # kommentarwort\n    text = 'stringwort'\n";
    assert!(has(&format!("{src}    mei"), "meineFunktion"));
    assert!(has(&format!("{src}    hö"), "höhe"));
    assert!(!has(&format!("{src}    komm"), "kommentarwort") && !has(&format!("{src}    str"), "stringwort"));
    assert!(has("whi", "while") && has("pri", "print"));
    assert_eq!(names("rows = 1\nrow = 2\nrow")[0], "row", "fertiges Wort zuerst");
    assert_eq!(names("rows = 1\nrow"), ["rows"], "das getippte Wort selbst ist kein Vorschlag");
    assert!(names("x = 1.").is_empty());
}

/// Tippen darf nichts ausführen, auch keine fremden Module.
#[test]
fn completion_never_runs_the_script() {
    let marker = std::env::temp_dir().join(format!("betterGE-editor-{}", std::process::id()));
    let path = marker.to_string_lossy().replace('\\', "/");
    names(&format!("import nicht_vorhanden\nopen('{path}', 'w').close()\nnicht_vorhanden."));
    assert!(!marker.exists());
}
