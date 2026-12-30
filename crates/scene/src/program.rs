//! `<Asset><Export>`: welches Programm die i3d zuletzt gespeichert hat.
use i3dxml::Document;

/// Version für Anzeige und i3d, `0.9.0-beta` als `0.9 Beta`.
pub fn version() -> String {
    let (number, stage) = env!("CARGO_PKG_VERSION").split_once('-').unwrap_or((env!("CARGO_PKG_VERSION"), ""));
    let number = number.strip_suffix(".0").unwrap_or(number);
    if stage.starts_with("beta") { format!("{number} Beta") } else { number.to_owned() }
}

/// Trägt Better GE ein. Ohne `<Export>` bleibt die i3d, wie sie ist: Viele Dateien des Basegames haben keinen.
pub(crate) fn stamp(doc: &mut Document) {
    let Some(export) = doc.find(doc.root(), "Asset").and_then(|a| doc.find(a, "Export")) else { return };
    doc.set(export, "program", "Better GE");
    doc.set(export, "version", &version());
    // Buildnummer des Maya-Exporters
    doc.remove_attr(export, "revision");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamped(xml: &str) -> String {
        let mut doc = Document::parse(xml).unwrap();
        stamp(&mut doc);
        doc.write()
    }

    #[test]
    fn export_names_the_last_program() {
        let new = format!(r#"<Export program="Better GE" version="{}"/>"#, version());
        for old in [r#"<Export program="GIANTS Editor 64bit" version="10.0.14"/>"#, r#"<Export program="GIANTS Maya Exporter" version="10.0.0" revision="41901"/>"#] {
            let xml = |e: &str| format!("<i3D name=\"a\">\n  <Asset>\n    {e}\n  </Asset>\n</i3D>\n");
            assert_eq!(stamped(&xml(old)), xml(&new), "sonst unverändert");
        }
        let without = "<i3D name=\"a\">\n  <Files/>\n</i3D>\n";
        assert_eq!(stamped(without), without);
    }
}
