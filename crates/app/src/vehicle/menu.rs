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
            Section::Drive => t!("Engine and tires"),
            Section::Equipment => t!("Equipment"),
            Section::Colors => t!("Colors"),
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
            "ackermannSteering" => t!("Steering"),
            "differential" => t!("Differential"),
            "pipe" => t!("Discharge pipe"),
            "folding" => t!("Folding mechanism"),
            "wheel" => t!("Tires##config"),
            "motor" => t!("Engine"),
            "rimColor" => t!("Rim color"),
            "baseColor" => t!("Base color"),
            "designColor" => t!("Design color"),
            "wrappingColor" => t!("Wrap color"),
            "design" => t!("Design"),
            "frontloader" => t!("Front loader"),
            "attacherJoint" => t!("Attachment"),
            "inputAttacherJoint" => t!("Hitch"),
            "fillUnit" => t!("Fill amount"),
            "fillVolume" => t!("Fill volume"),
            "component" => t!("Components"),
            "consumer" => t!("Consumption"),
            "vehicleType" => t!("Vehicle type"),
            "configurationSet" | "configurationSets" => t!("Combination"),
            "trailer" => t!("Body"),
            "cover" => t!("Cover"),
            "tensionBelts" => t!("Tension belts"),
            "beaconLight" => t!("Beacon lights"),
            "workArea" | "variableWorkWidth" => t!("Working width"),
            "workMode" => t!("Work mode"),
            "ridgeMarker" => t!("Row markers"),
            "plow" | "roller" | "ai" => t!("Version"),
            "dischargeable" => t!("Unloading"),
            "winch" => t!("Winch"),
            _ => base,
        };
        format!("{label}{}", &name[base.len()..])
    }
}

/// Häufige Shop-Texte. Die Sprachdateien des Spiels liegen nur gepackt vor.
fn translate(name: &str) -> &str {
    match name {
        "Yes" => t!("Yes"),
        "No" => t!("No"),
        "Default" | "DEFAULT" => t!("Default"),
        "WheelBroad" => t!("Wide tires"),
        "WheelBroadWeights" => t!("Wide tires with wheel weights"),
        "WheelMedium" => t!("Medium tires"),
        "WheelMediumWeights" => t!("Medium tires with wheel weights"),
        "WheelNarrow" => t!("Row crop tires"),
        "WheelNarrow1500mm" => t!("Row crop tires (1500 mm)"),
        "WheelWeights" => t!("Wheel weights"),
        "WheelCommunal" => t!("Municipal tires"),
        "TwinWheelsAll" => t!("Twin wheels"),
        "TwinWheelsAllWeights" => t!("Twin wheels with wheel weights"),
        "TwinWheelsBack" => t!("Twin wheels rear"),
        "TwinWheelsFront" => t!("Twin wheels front"),
        "TwinWheelsNarrow" => t!("Narrow twin wheels"),
        "TwinWheelsBackNarrow" => t!("Narrow twin wheels rear"),
        "Crawler" => t!("Crawler tracks"),
        "CrawlerBroad" => t!("Wide crawler tracks"),
        "TracksWeights" => t!("Tracks with weights"),
        "None" | "None02" | "Without" | "Empty" => t!("Without"),
        "Tinted" => t!("Tinted"),
        "ShortPipe" => t!("Short pipe"),
        "LongPipe" => t!("Long pipe"),
        "Extension" => t!("Extension"),
        "Wide" | "Big" => t!("Large"),
        "Small" => t!("Small"),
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
        .unwrap_or_else(|| t!("Variant {}", i + 1));
    let price = get("price").filter(|s| s != "0").map(|s| format!(" · {s} €")).unwrap_or_default();
    format!("{}. {}{price}", i + 1, translate(&name))
}
