//! Farbgruppen: Varianten der XML, dahinter Standardfarben und eine frei gewählte Farbe.
//!
//! Das Spiel ergänzt die Standardfarben nur bei `useDefaultColors`. Die Config-Preview bietet sie bei jeder Farbgruppe an.
use super::config::{Config, Group};
use crate::presets::{Finish, Library};
use i3dxml::Document;
use scene::math::parse_floats;
use scene::NodeId;

/// Farben aus `brandMaterialTemplates.xml`. Die Liste des Spiels steht in keiner lesbaren Datei, diese hier ist eine
/// eigene Auswahl aus den markenneutralen und bekannten Markenfarben des Basegames.
pub const DEFAULTS: [&str; 34] = [
    "SHARED_WHITE2", "SHARED_BEIGE", "SHARED_SILVER", "SHARED_GREYLIGHT", "SHARED_GREY", "SHARED_GREYDARK", "SHARED_BLACKONYX", "SHARED_BLACKJET",
    "JOHNDEERE_YELLOW1", "JCB_YELLOW1", "CHALLENGER_YELLOW1", "SCHOUTEN_ORANGE1", "KUBOTA_ORANGE1", "FENDT_RED1", "CASEIH_RED1", "MASSEYFERGUSON_RED",
    "HARDI_RED", "SHARED_REDCRIMSON", "SHARED_BROWN", "LIZARD_PINK1", "LIZARD_PURPLE1", "NEWHOLLAND_BLUE1", "LEMKEN_BLUE1", "VALTRA_BLUE1", "ROPA_BLUE",
    "SHARED_BLUENAVY", "LIZARD_ECRU1", "LIZARD_OLIVE1", "JOHNDEERE_GREEN1", "FENDT_NEWGREEN1", "FENDT_OLDGREEN1", "KOTTE_GREEN2", "DEUTZ_GREEN5", "CLAAS_GREEN1",
];

/// `rimColorConfiguration`, `designColor2Configuration` …
pub fn is_color(tag: &str) -> bool {
    tag.strip_suffix("Configuration").is_some_and(|t| t.trim_end_matches(|c: char| c.is_ascii_digit()).ends_with("Color"))
}

/// Farbe aus einem Vorlagennamen oder drei Zahlen.
pub fn parse(library: &Library, value: &str) -> Option<String> {
    let named = Finish::new(library, value, true).and_then(|f| f.color().map(str::to_owned));
    named.or_else(|| (parse_floats(value).len() == 3).then(|| value.trim().to_owned()))
}

fn rgb(value: &str) -> [f32; 3] {
    let v = parse_floats(value);
    [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(1.0))
}

impl Group {
    /// Beschriftungen der ergänzten Farben, `first` = Zahl der Varianten der XML.
    pub(super) fn default_labels(first: usize) -> Vec<String> {
        let names = DEFAULTS.iter().enumerate().map(|(i, n)| format!("{}. {n}", first + i + 1));
        names.chain([format!("{}. {}", first + DEFAULTS.len() + 1, t!("Custom color"))]).collect()
    }

    pub fn is_color(&self) -> bool {
        is_color(&self.tag)
    }

    /// Variante „Eigene Farbe“.
    pub fn custom_index(&self) -> usize {
        self.labels.len() - 1
    }
}

impl Config {
    /// Lack der Variante `i` einer Farbgruppe.
    pub fn color_finish(&self, g: usize, i: usize, library: &Library) -> Finish {
        let (xml, group): (&Document, &Group) = (&self.xml, &self.groups[g]);
        let node: Option<NodeId> = group.nodes.get(i).copied();
        let own = node.and_then(|n| xml.get_raw(n, "materialTemplateName"));
        let defaults = node.is_none() || matches!(xml.get_raw(group.parent, "useDefaultColors"), Some("true" | "1"));
        let template = own.or_else(|| defaults.then(|| xml.get_raw(group.parent, "defaultColorMaterialTemplateName").unwrap_or("calibratedPaint")));
        let mut f = template.and_then(|name| Finish::new(library, name, false)).unwrap_or_default();
        let color = match node {
            Some(n) => xml.get_raw(n, "color").and_then(|s| parse(library, s)),
            None => match DEFAULTS.get(i - group.nodes.len()) {
                Some(name) => parse(library, name),
                None => Some(group.custom.map(|c| c.to_string()).join(" ")),
            },
        };
        match color {
            Some(color) => f.set("colorScale", &color),
            None if f.color().is_none() => f.set("colorScale", "1 1 1"),
            None => {}
        }
        f
    }

    /// Farbe der Variante `i` (linear), für die Anzeige im Fenster.
    pub fn color_of(&self, g: usize, i: usize, library: &Library) -> [f32; 3] {
        self.color_finish(g, i, library).color().map_or([1.0; 3], rgb)
    }

    /// Eigene Farbe (linear) setzen und wählen.
    pub fn select_color(&mut self, g: usize, color: [f32; 3]) {
        let group = &mut self.groups[g];
        group.custom = color.map(|c| c.clamp(0.0, 1.0));
        group.selected = group.custom_index();
    }

    /// Farbe nach Namen: Variante oder Standardfarbe der Gruppe, sonst jede Farbe des Basegames als eigene Farbe.
    pub fn select_color_name(&mut self, g: usize, name: &str, library: &Library) -> bool {
        let first = self.groups[g].nodes.len();
        let own = self.groups[g].nodes.iter().position(|&n| self.xml.get_raw(n, "materialTemplateName") == Some(name));
        if let Some(i) = own.or_else(|| DEFAULTS.iter().position(|d| *d == name).map(|i| first + i)) {
            self.select(g, i);
            return true;
        }
        let Some(color) = library.brand(name).map(|b| b.color()) else { return false };
        self.select_color(g, color);
        true
    }
}
