//! Sprache der Oberfläche. Im Quelltext stehen alle Texte auf Englisch, je weiterer Sprache gibt es eine Datei
//! `locales/<Kürzel>.json` mit `"English": "Übersetzung"`.
//!
//! - `t!("Save")` / `t!("{n} object(s) deleted")`: Text zum Anzeigen, Syntax wie `format!`.
//! - `tn!("Save")`: Text in einer Konstante merken, beim Anzeigen mit [`tr`] übersetzen.
//! - `t!("Back##side")`: Der Zusatz hinter `##` unterscheidet gleiche englische Texte und wird nie angezeigt.
//!
//! Der Test `locales` prüft, dass keine Übersetzung fehlt und alle Platzhalter stimmen.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

pub use i18n_macros::t;
use serde::{Deserialize, Serialize};

/// Merkt einen Text zum Übersetzen vor, ohne ihn zu übersetzen (für `const` und `static`).
#[macro_export]
macro_rules! tn {
    ($text:literal) => {
        $text
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Language {
    #[default]
    English,
    German,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::English, Language::German];

    /// Name in der Sprache selbst.
    pub fn name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::German => "Deutsch",
        }
    }

    /// Kürzel wie in den Sprachdateien des Spiels.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::German => "de",
        }
    }

    /// Sprache von Windows, sonst Englisch.
    pub fn system() -> Language {
        #[cfg(windows)]
        {
            const LANG_GERMAN: u16 = 0x07;
            // SAFETY: Aufruf ohne Parameter und Vorbedingungen.
            let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
            if id & 0x3ff == LANG_GERMAN {
                return Language::German;
            }
        }
        Language::English
    }

    fn file(self) -> Option<&'static str> {
        match self {
            Language::English => None,
            Language::German => Some(include_str!("../locales/de.json")),
        }
    }

    /// Übersetzungen dieser Sprache (`None`: Quelltexte).
    pub fn texts(self) -> Option<&'static HashMap<String, String>> {
        static TEXTS: [OnceLock<Option<HashMap<String, String>>>; Language::ALL.len()] = [const { OnceLock::new() }; Language::ALL.len()];
        TEXTS[self as usize].get_or_init(|| self.file().map(|json| serde_json::from_str(json).expect("locales/*.json"))).as_ref()
    }
}

impl Language {
    /// Übersetzung → Quelltext, nur für Texte ohne Platzhalter.
    fn sources(self) -> &'static HashMap<&'static str, &'static str> {
        static SOURCES: [OnceLock<HashMap<&'static str, &'static str>>; Language::ALL.len()] = [const { OnceLock::new() }; Language::ALL.len()];
        SOURCES[self as usize].get_or_init(|| {
            let texts = self.texts().into_iter().flatten().filter(|(source, _)| !source.contains('{'));
            texts.map(|(source, text)| (text.as_str(), source.as_str())).collect()
        })
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

pub fn set_language(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    Language::ALL[CURRENT.load(Ordering::Relaxed) as usize]
}

/// Übersetzung eines Textes. Unbekannte Texte (z. B. Namen aus einer Datei) kommen unverändert zurück.
pub fn tr(text: &str) -> &str {
    translate(language(), text)
}

fn translate(language: Language, text: &str) -> &str {
    match language.texts().and_then(|t| t.get(text)) {
        Some(found) => found,
        None => text.split("##").next().unwrap_or(text),
    }
}

/// Setzt die fertig formatierten Werte (getrennt durch U+001F) in die Übersetzung ein. Aufruf nur über `t!`.
#[doc(hidden)]
pub fn fill(text: &'static str, values: &str) -> String {
    let language = language();
    let out = fill_in(language, text, values);
    if language != Language::English {
        RECENT.lock().unwrap_or_else(|e| e.into_inner()).add(&out, text, values);
    }
    out
}

/// Zuletzt erzeugte Texte mit Quelltext und Werten, damit das Log sie auf Englisch zeigen kann. Zwei Generationen
/// begrenzen den Speicher, ohne gerade entstandene Texte zu verlieren.
#[derive(Default)]
struct Recent {
    new: Generation,
    old: Generation,
}

type Generation = Option<HashMap<String, (&'static str, String)>>;

static RECENT: Mutex<Recent> = Mutex::new(Recent { new: None, old: None });
const GENERATION: usize = 4096;

impl Recent {
    fn add(&mut self, out: &str, text: &'static str, values: &str) {
        let new = self.new.get_or_insert_default();
        if new.contains_key(out) {
            return;
        }
        new.insert(out.into(), (text, values.into()));
        if new.len() >= GENERATION {
            self.old = self.new.take();
        }
    }

    fn get(&self, out: &str) -> Option<(&'static str, String)> {
        [&self.new, &self.old].into_iter().flatten().find_map(|g| g.get(out)).cloned()
    }
}

/// Englische Fassung einer mit `t!` erzeugten Meldung, samt eingesetzter Meldungen. Fürs Log, das unabhängig von der
/// Oberfläche immer englisch ist. Anderer Text kommt unverändert zurück.
pub fn english(message: &str) -> Cow<'_, str> {
    if language() == Language::English { Cow::Borrowed(message) } else { english_from(language(), message, 0) }
}

fn english_from(language: Language, message: &str, depth: usize) -> Cow<'_, str> {
    let found = RECENT.lock().unwrap_or_else(|e| e.into_inner()).get(message);
    if let Some((text, values)) = found.filter(|_| depth < 8) {
        let mut before = "";
        let mut english = Vec::new();
        let mut values = values.split('\u{1f}');
        for piece in pieces(text) {
            match piece {
                Piece::Text(t) => before = t,
                Piece::Value(_) => {
                    let value = values.next().unwrap_or_default();
                    // In Anführungszeichen stehen Namen aus der Map, die zufällig wie ein Text heißen können
                    english.push(if before.ends_with(['“', '"']) { value.to_string() } else { english_from(language, value, depth + 1).into_owned() });
                    before = "";
                }
            }
        }
        return Cow::Owned(fill_in(Language::English, text, &english.join("\u{1f}")));
    }
    match language.sources().get(message) {
        Some(source) => Cow::Borrowed(translate(Language::English, source)),
        None => wrapped(language, message, depth).map_or(Cow::Borrowed(message), Cow::Owned),
    }
}

/// Meldungen, die mit `format!("{ort}: {meldung}")` ergänzt oder zeilenweise verbunden wurden. Einzelne Wörter hinter
/// dem Doppelpunkt sind eher Namen als Meldungen und bleiben.
fn wrapped(language: Language, message: &str, depth: usize) -> Option<String> {
    if depth >= 8 {
        return None;
    }
    if message.contains('\n') {
        let lines: Vec<_> = message.split('\n').map(|l| english_from(language, l, depth + 1)).collect();
        return Some(lines.join("\n"));
    }
    let (place, rest) = message.split_once(": ")?;
    if !rest.contains(' ') {
        return None;
    }
    Some(format!("{place}: {}", english_from(language, rest, depth + 1)))
}

fn fill_in(language: Language, text: &str, values: &str) -> String {
    let values: Vec<&str> = values.split('\u{1f}').collect();
    let names: Vec<&str> = pieces(text).filter_map(|p| if let Piece::Value(n) = p { Some(n) } else { None }).collect();
    let mut used = vec![false; names.len()];
    let mut out = String::with_capacity(text.len() + 32);
    for piece in pieces(translate(language, text)) {
        match piece {
            Piece::Text(t) => out.push_str(t),
            Piece::Value(name) => {
                let free = (0..names.len()).find(|&i| names[i] == name && !used[i]);
                if let Some(i) = free.or_else(|| names.iter().position(|n| *n == name)) {
                    used[i] = true;
                    out.push_str(values.get(i).copied().unwrap_or_default());
                }
            }
        }
    }
    out
}

#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Text(&'a str),
    Value(&'a str),
}

fn pieces(mut text: &str) -> impl Iterator<Item = Piece<'_>> {
    std::iter::from_fn(move || {
        let first = *text.as_bytes().first()?;
        let (len, piece) = match first {
            b'{' | b'}' if text.as_bytes().get(1) == Some(&first) => (2, Piece::Text(&text[..1])),
            b'{' => {
                let end = text.find('}').map_or(text.len(), |i| i + 1);
                (end, Piece::Value(&text[..end]))
            }
            _ => {
                let end = text.char_indices().skip(1).find(|(_, c)| matches!(c, '{' | '}')).map_or(text.len(), |(i, _)| i);
                (end, Piece::Text(&text[..end]))
            }
        };
        text = &text[len..];
        Some(piece)
    })
}

/// Platzhalter eines Textes in Reihenfolge.
pub fn placeholders(text: &str) -> Vec<&str> {
    pieces(text).filter_map(|p| if let Piece::Value(n) = p { Some(n) } else { None }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_values_follow_their_placeholder() {
        let en = "Material “{}” of “{name}” does not fit";
        let de = Language::German;
        assert_eq!(fill_in(de, en, "a\u{1f}b"), "Material “a” of “b” does not fit", "ohne Übersetzung bleibt der Quelltext");
        // de.json dreht hier die Reihenfolge um
        assert_eq!(fill_in(de, "Material of “{name}” does not fit “{}”", "a\u{1f}b"), "Material von „a“ passt nicht auf „b“");
        assert_eq!(translate(de, "Save"), "Speichern");
        assert_eq!(translate(de, "Back##side"), "Hinten");
        assert_eq!(translate(Language::English, "Back##side"), "Back");
    }

    #[test]
    fn log_shows_the_english_source_of_translated_messages() {
        let de = Language::German;
        let mut add = |text: &'static str, values: &str| {
            let out = fill_in(de, text, values);
            RECENT.lock().unwrap().add(&out, text, values);
            out
        };
        let reason = add("Layer {name:?} not found", "\"Baum\"");
        let outer = add("Settings unreadable ({e}); backed up as {} – default values", &format!("{reason}\u{1f}x.ron"));
        assert!(outer.contains(&reason), "{outer}");
        assert_eq!(english_from(de, &outer, 0), "Settings unreadable (Layer \"Baum\" not found); backed up as x.ron – default values");
        assert_eq!(english_from(de, &format!("START_FS: main: {reason}"), 0), "START_FS: main: Layer \"Baum\" not found", "Ortsangabe davor");
        assert_eq!(english_from(de, "name: Speichern", 0), "name: Speichern", "einzelnes Wort ist ein Name");
        assert_eq!(english_from(de, "Speichern", 0), "Save");
        assert_eq!(english_from(de, "wgpu says no", 0), "wgpu says no");
    }
}
