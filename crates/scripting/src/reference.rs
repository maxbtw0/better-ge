//! Übersicht der API zum Nachschlagen für den MCP, gelesen aus der Tabelle am Anfang von `api.rs`.

struct Entry {
    section: &'static str,
    function: String,
    text: String,
}

fn entries() -> Vec<Entry> {
    let mut section = "Scene";
    let mut out = Vec::new();
    for line in include_str!("api.rs").lines().take_while(|l| l.starts_with("//!")) {
        let Some(row) = line.strip_prefix("//! | ") else { continue };
        let Some((function, text)) = row.trim_end().trim_end_matches('|').split_once(" | ") else { continue };
        if let Some(name) = function.strip_prefix("**") {
            section = name.trim_end_matches("**");
        } else if function != "Funktion" {
            let clean = |s: &str| s.replace("\\|", "|").trim().to_string();
            out.push(Entry { section, function: clean(function), text: clean(text) });
        }
    }
    out
}

/// Zeilen, die alle Wörter aus `search` enthalten. Ohne Suche nur die Funktionen nach Themen.
pub fn lookup(search: &str) -> String {
    let words: Vec<String> = search.to_lowercase().split_whitespace().map(|w| w.trim_start_matches("ge.").to_string()).collect();
    let mut out = String::new();
    let mut section = "";
    for e in entries() {
        let all = format!("{} {} {}", e.section, e.function, e.text).to_lowercase();
        if !words.iter().all(|w| all.contains(w.as_str())) {
            continue;
        }
        if e.section != section {
            section = e.section;
            out += &format!("\n## {section}\n");
        }
        out += &if words.is_empty() { format!("{}\n", e.function) } else { format!("{}: {}\n", e.function, e.text) };
    }
    out.trim_start().to_string()
}

#[test]
fn reference_lists_and_searches_the_api() {
    let all = lookup("");
    assert!(all.contains("## Splines") && all.contains("`getSelected()`") && all.contains("packMod") && !all.contains("Funktion"), "{all}");
    let found = lookup("ge.sculptTerrain");
    assert!(found.contains("smooth") && !found.contains("getSelected"), "{found}");
    assert_eq!(lookup("gibtsnicht"), "");
}
