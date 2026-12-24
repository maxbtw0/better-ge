//! Text und CDATA eines Elements lesen und ändern. Kommentare, umgebender Leerraum und die Art des Textes
//! (CDATA oder nicht) bleiben dabei erhalten.

use crate::doc::{Document, EditError, Encoding, NodeId};
use crate::unescape;

const CDATA: &str = "<![CDATA[";

fn cdata(raw: &str) -> Option<&str> {
    raw.strip_prefix(CDATA)?.strip_suffix("]]>")
}

/// Zeichendaten außerhalb von CDATA, minimal maskiert (Anführungszeichen bleiben lesbar).
fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace("]]>", "]]&gt;")
}

impl Document {
    /// Text des Elements ohne Kommentare: CDATA wörtlich, übriger Text entmaskiert und ohne Leerraum am Rand.
    /// Zeilenenden sind immer `\n`. `None`, wenn es Unterelemente hat.
    pub fn content(&self, id: NodeId) -> Option<String> {
        if self.children(id).next().is_some() {
            return None;
        }
        let texts = || self.child_nodes(id).iter().filter_map(|&c| self.text(c)).filter(|t| !t.starts_with("<!--") && !t.starts_with("<?"));
        let out: String = if texts().any(|t| cdata(t).is_some()) {
            // `]]>` steht als zwei CDATA-Abschnitte in der Datei, nach `set_content` noch in einem Textknoten
            texts().map(|t| cdata(t).map_or_else(|| unescape(t.trim()).into_owned(), |c| c.replace("]]><![CDATA[", ""))).collect()
        } else {
            unescape(texts().collect::<String>().trim()).into_owned()
        };
        Some(out.replace("\r\n", "\n"))
    }

    /// Steht der Text des Elements in CDATA?
    pub fn is_cdata(&self, id: NodeId) -> bool {
        self.child_nodes(id).iter().any(|&c| self.text(c).is_some_and(|t| cdata(t).is_some()))
    }

    /// Text des Elements ersetzen. Vorhandenes CDATA bleibt CDATA, sonst entscheidet `prefer_cdata`. Fehler bei Unterelementen.
    pub fn set_content(&mut self, id: NodeId, value: &str, prefer_cdata: bool) -> Result<(), EditError> {
        if !self.is_element(id) {
            return Err(EditError::NotAnElement);
        }
        if self.children(id).next().is_some() {
            return Err(EditError::HasChildren);
        }
        let kids: Vec<(NodeId, String)> = self.child_nodes(id).iter().map(|&c| (c, self.text(c).unwrap_or_default().to_string())).collect();
        let is_text = |t: &str| !t.trim().is_empty() && !t.starts_with("<!--") && !t.starts_with("<?");
        let had_cdata = kids.iter().any(|(_, t)| cdata(t).is_some());
        let main = kids.iter().find(|(_, t)| cdata(t).is_some()).or_else(|| kids.iter().find(|(_, t)| is_text(t))).cloned();
        // In CDATA gibt es keine Zeichenverweise: was die Kodierung nicht darstellen kann, muss außerhalb stehen.
        let representable = self.encoding() == Encoding::Utf8 || value.chars().all(|c| c as u32 <= 0xFF);
        let value = value.replace("\r\n", "\n").replace('\n', &self.eol_of(id));
        let raw = if (had_cdata || (main.is_none() && prefer_cdata)) && representable {
            format!("{CDATA}{}]]>", value.replace("]]>", "]]]]><![CDATA[>"))
        } else {
            // Leerraum um den alten Text gehört zur Formatierung
            let old = main.as_ref().filter(|(_, t)| cdata(t).is_none()).map_or("", |(_, t)| t);
            let lead = &old[..old.len() - old.trim_start().len()];
            let tail = &old[old.trim_end().len()..];
            format!("{lead}{}{tail}", escape_text(&value))
        };
        for (n, _) in kids.iter().filter(|(n, t)| is_text(t) && Some(n) != main.as_ref().map(|m| &m.0)) {
            self.set_raw_text(*n, "");
        }
        match main {
            Some((n, _)) => self.set_raw_text(n, &raw),
            // Nur Leerraum: ersetzen; daneben ein Kommentar: dahinter anfügen
            None => match kids.iter().all(|(_, t)| t.trim().is_empty()).then(|| kids.first()).flatten() {
                Some((n, _)) => {
                    self.set_raw_text(*n, &raw);
                    for (n, _) in &kids[1..] {
                        self.set_raw_text(*n, "");
                    }
                }
                None => self.push_raw_text(id, &raw),
            },
        }
        Ok(())
    }
}
