//! Reihenfolge und Beschriftung der Konfigurationen, angelehnt an den Shop im Spiel.
use super::config::{Config, Group};
use i3dxml::Document;
use scene::NodeId;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    Drive,
    Equipment,
    Colors,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Drive, Section::Equipment, Section::Colors];

    pub fn title(self) -> &'static str {
        match self {
            Section::Drive => "Motor und Reifen",
            Section::Equipment => "Ausstattung",
            Section::Colors => "Farben",
        }
    }
}

/// Der Shop bietet diese Gruppen nicht an, andere Varianten schalten sie über `…ConfigurationIndex`.
const INTERNAL: [&str; 6] = [
    "ackermannSteeringConfiguration",
    "differentialConfiguration",
    "consumerConfiguration",
    "connectionHoseConfiguration",
    "powerTakeOffConfiguration",
    "handToolHolderConfiguration",
];

impl Config {
    /// Gruppen eines Abschnitts mit mindestens zwei Varianten: Motor vor Bereifung, sonst wie in der XML.
    pub fn menu(&self, section: Section) -> Vec<usize> {
        let place = |g: &Group| match g.tag.as_str() {
            "motorConfiguration" => (Section::Drive, 0),
            "wheelConfiguration" => (Section::Drive, 1),
            t if t.trim_end_matches("Configuration").trim_end_matches(|c: char| c.is_ascii_digit()).ends_with("Color") => (Section::Colors, 0),
            _ => (Section::Equipment, 0),
        };
        let shown = |g: &Group| g.labels.len() > 1 && !INTERNAL.contains(&g.tag.as_str()) && place(g).0 == section;
        let mut out: Vec<usize> = (0..self.groups.len()).filter(|&i| shown(&self.groups[i])).collect();
        out.sort_by_key(|&i| place(&self.groups[i]).1);
        out
    }

    /// Hersteller je Variante einer Gruppe (`brand`), leer ohne Angaben.
    pub fn brands(&self, group: usize) -> Vec<&str> {
        let brands: Vec<_> = self.groups[group].nodes.iter().map(|&n| self.xml.get_raw(n, "brand").unwrap_or("")).collect();
        if brands.iter().all(|b| b.is_empty()) { Vec::new() } else { brands }
    }

    /// Hersteller einer fest vorgegebenen Bereifung wechseln, möglichst zur gleichnamigen Variante.
    pub fn select_brand(&mut self, group: usize, brand: &str) -> bool {
        let name = |c: &Config, i: usize| c.xml.get_raw(c.groups[group].nodes[i], "name").map(str::to_owned);
        let current = name(self, self.groups[group].selected);
        let of_brand: Vec<usize> = self.brands(group).iter().enumerate().filter(|(_, b)| b.eq_ignore_ascii_case(brand)).map(|(i, _)| i).collect();
        let Some(&i) = of_brand.iter().find(|&&i| name(self, i) == current).or(of_brand.first()) else { return false };
        self.select(group, i);
        true
    }
}

impl Group {
    pub fn label(&self) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        let name = self.tag.trim_end_matches("Configuration");
        let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let label = match base {
            "ackermannSteering" => "Lenkung",
            "differential" => "Differenzial",
            "pipe" => "Auswurfrohr",
            "folding" => "Klappmechanik",
            "wheel" => "Bereifung",
            "motor" => "Motor",
            "rimColor" => "Felgenfarbe",
            "baseColor" => "Grundfarbe",
            "designColor" => "Designfarbe",
            "wrappingColor" => "Folienfarbe",
            "design" => "Design",
            "frontloader" => "Frontlader",
            "attacherJoint" => "Anbau",
            "inputAttacherJoint" => "Anhängung",
            "fillUnit" => "Füllmenge",
            "fillVolume" => "Füllvolumen",
            "component" => "Komponenten",
            "consumer" => "Verbrauch",
            "vehicleType" => "Fahrzeugtyp",
            "configurationSet" | "configurationSets" => "Kombination",
            "trailer" => "Aufbau",
            "cover" => "Abdeckung",
            "tensionBelts" => "Spanngurte",
            "beaconLight" => "Rundumleuchten",
            "workArea" | "variableWorkWidth" => "Arbeitsbreite",
            "workMode" => "Arbeitsmodus",
            "ridgeMarker" => "Spuranreißer",
            "plow" | "roller" | "ai" => "Ausführung",
            "dischargeable" => "Entladung",
            "winch" => "Seilwinde",
            _ => base,
        };
        format!("{label}{}", &name[base.len()..])
    }
}

/// Häufige Shop-Texte. Die Sprachdateien des Spiels liegen nur gepackt vor.
fn translate(name: &str) -> &str {
    match name {
        "Yes" => "Ja",
        "No" => "Nein",
        "Default" | "DEFAULT" => "Standard",
        "WheelBroad" => "Breitreifen",
        "WheelBroadWeights" => "Breitreifen mit Radgewichten",
        "WheelMedium" => "Mittlere Reifen",
        "WheelMediumWeights" => "Mittlere Reifen mit Radgewichten",
        "WheelNarrow" => "Pflegereifen",
        "WheelNarrow1500mm" => "Pflegereifen (1500 mm)",
        "WheelWeights" => "Radgewichte",
        "WheelCommunal" => "Kommunalreifen",
        "TwinWheelsAll" => "Zwillingsreifen",
        "TwinWheelsAllWeights" => "Zwillingsreifen mit Radgewichten",
        "TwinWheelsBack" => "Zwillingsreifen hinten",
        "TwinWheelsFront" => "Zwillingsreifen vorn",
        "TwinWheelsNarrow" => "Schmale Zwillingsreifen",
        "TwinWheelsBackNarrow" => "Schmale Zwillingsreifen hinten",
        "Crawler" => "Raupenlaufwerk",
        "CrawlerBroad" => "Breites Raupenlaufwerk",
        "TracksWeights" => "Raupen mit Gewichten",
        "None" | "None02" | "Without" | "Empty" => "Ohne",
        "Tinted" => "Getönt",
        "ShortPipe" => "Kurzes Rohr",
        "LongPipe" => "Langes Rohr",
        "Extension" => "Erweiterung",
        "Wide" | "Big" => "Groß",
        "Small" => "Klein",
        _ => name,
    }
}

pub(super) fn label(doc: &Document, n: NodeId, i: usize) -> String {
    let get = |key| doc.get(n, key).map(|s| s.into_owned()).filter(|s| !s.trim().is_empty());
    let name = get("name").map(|s| s.strip_prefix("$l10n_configuration_value").map_or(s.clone(), str::to_owned));
    let name = name
        .filter(|s| !s.starts_with("$l10n_"))
        .or_else(|| get("materialTemplateName"))
        .or_else(|| get("saveId"))
        .unwrap_or_else(|| format!("Variante {}", i + 1));
    let price = get("price").filter(|s| s != "0").map(|s| format!(" · {s} €")).unwrap_or_default();
    format!("{}. {}{price}", i + 1, translate(&name))
}
