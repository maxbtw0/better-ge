//! Namen der Konfigurationen wie im Shop. `$l10n_…` steht für einen Text des Mods oder des Spiels.
//! Die Sprachdateien des Spiels liegen nur gepackt vor, deshalb sind seine Texte hier in eigenen Worten hinterlegt.
use std::{borrow::Cow, collections::HashMap, path::Path};

const PREFIX: &str = "$l10n_";

/// Eigene Texte eines Mods aus der `modDesc.xml`.
#[derive(Default)]
pub struct Texts(HashMap<String, String>);

impl Texts {
    /// Texte des Mods, zu dem die XML gehört. Ohne Mod oder bei defekten Dateien bleibt die Liste leer.
    pub fn load(xml: &Path) -> Self {
        let mut texts = HashMap::new();
        let Some(root) = scene::paths::mod_root(xml) else { return Self(texts) };
        let Ok(desc) = super::read(&root.join("modDesc.xml")) else { return Self(texts) };
        let Some(l10n) = desc.find(desc.root(), "l10n") else { return Self(texts) };
        // Wie im Spiel: eigene Sprache, sonst Englisch, sonst Deutsch
        let languages = [i18n::language().code(), "en", "de"];
        for n in desc.children(l10n).filter(|&n| desc.tag(n) == "text") {
            let Some(key) = desc.get(n, "name") else { continue };
            if let Some(text) = languages.iter().find_map(|l| desc.element_text(desc.find(n, l)?)) {
                texts.insert(key.into_owned(), text.trim().to_owned());
            }
        }
        if let Some(prefix) = desc.get(l10n, "filenamePrefix") {
            let file = |l: &&str| super::read(&root.join(format!("{}_{l}.xml", prefix.trim()))).ok();
            if let Some(doc) = languages.iter().find_map(file) {
                for n in doc.iter() {
                    let (key, text) = match doc.tag(n) {
                        "text" => ("name", "text"),
                        "e" => ("k", "v"),
                        _ => continue,
                    };
                    if let (Some(key), Some(text)) = (doc.get(n, key), doc.get(n, text)) {
                        texts.insert(key.into_owned(), text.trim().to_owned());
                    }
                }
            }
        }
        Self(texts)
    }

    fn one<'a>(&'a self, value: &'a str) -> Cow<'a, str> {
        let Some(key) = value.strip_prefix(PREFIX) else { return value.into() };
        match self.0.get(key).map(String::as_str).or_else(|| game(key)) {
            Some(text) => text.into(),
            None => readable(key).into(),
        }
    }

    /// `name` oder `title` mit den durch `|` getrennten `params` anstelle von `%s`.
    pub fn resolve(&self, value: &str, params: Option<&str>) -> String {
        let text = self.one(value.trim());
        let Some(params) = params else { return text.into_owned() };
        let mut parts = text.split("%s");
        let mut out = parts.next().unwrap_or_default().to_owned();
        let mut params = params.split('|');
        for part in parts {
            out += &self.one(params.next().unwrap_or_default().trim());
            out += part;
        }
        out
    }
}

/// Lesbarer Name aus einem unbekannten Schlüssel: `configuration_valueLightBar` → `Light bar`.
pub fn readable(key: &str) -> String {
    let name = key.split_once('_').map_or(key, |(_, name)| name);
    let name = name.strip_prefix("value").filter(|rest| !rest.is_empty()).unwrap_or(name);
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let last = i.checked_sub(1).map(|i| chars[i]);
        let word = last.is_some_and(|l| (l.is_lowercase() && c.is_uppercase()) || (l.is_alphabetic() && c.is_ascii_digit()));
        if word {
            out.push(' ');
        }
        match c {
            '_' => out.push(' '),
            c if i == 0 => out.extend(c.to_uppercase()),
            c if word && chars.get(i + 1).is_some_and(|n| n.is_lowercase()) => out.extend(c.to_lowercase()),
            c => out.push(c),
        }
    }
    out
}

/// Text des Spiels zu einem Schlüssel, soweit das Basegame ihn für Konfigurationen verwendet.
pub fn game(key: &str) -> Option<&'static str> {
    Some(match key.strip_prefix("configuration_").unwrap_or(key) {
        "action_bunkerDown" => t!("Hopper lowered"),
        "action_bunkerUp" => t!("Hopper raised"),
        "category_manureSpreaders" | "manureSpreader" | "typeDesc_manureSpreader" => t!("Manure spreader"),
        "additionalLights" => t!("Additional lights"),
        "additionalWeight" => t!("Additional weight"),
        "additionalWeightX" => t!("Additional weight %s kg"),
        "aeroParts" => t!("Aerodynamic parts"),
        "antenna" => t!("Antenna"),
        "attacherJointBack" => t!("Rear hitch"),
        "augerWagon" | "typeDesc_augerWagon" => t!("Auger wagon"),
        "baleNet" => t!("Bale net"),
        "baleTwine" => t!("Bale twine"),
        "baleWrap" => t!("Bale wrap"),
        "baseColor" => t!("Base color"),
        "batteryCapacity" => t!("Battery capacity"),
        "beacon" => t!("Beacon lights"),
        "billboard" => t!("Billboard"),
        "capacityX" => t!("Capacity %s"),
        "chassisColor" => t!("Chassis color"),
        "coverColor" => t!("Cover color"),
        "crane" => t!("Crane"),
        "craneColor" => t!("Crane color"),
        "crossBoard" => t!("Crossboard"),
        "design" => t!("Design"),
        "designColor" => t!("Design color"),
        "door" => t!("Door"),
        "dualExhaust" => t!("Dual exhaust"),
        "equipment" => t!("Equipment"),
        "extension" | "valueExtension" => t!("Extension"),
        "extensionColor" => t!("Extension color"),
        "extensionFrame" => t!("Extension frame"),
        "fastCouplerEzBallast" => t!("EZ Ballast quick coupler"),
        "fender" => t!("Fenders"),
        "fertilizer" => t!("Fertilizer"),
        "fertilizerUnit" => t!("Fertilizer unit"),
        "frontGuard" => t!("Front guard"),
        "frontMounting" => t!("Front attachment"),
        "frontWeightX" => t!("Front weight %s kg"),
        "frontweight" => t!("Front weight"),
        "fueltank" => t!("Fuel tank"),
        "grape" => t!("Grapes"),
        "grillColor" => t!("Grille color"),
        "harvesterHeadPotato" => t!("Potato header"),
        "horn" => t!("Horn"),
        "inputAttacher3Point" => t!("Three-point hitch"),
        "inputAttacherFrontLoader" => t!("Front loader"),
        "inputAttacherJoint" => t!("Hitch"),
        "inputAttacherTeleLoaders" => t!("Telehandler"),
        "inputAttacherWheelLoader" => t!("Wheel loader"),
        "intake" => t!("Air intake"),
        "interior" => t!("Interior"),
        "interiorCarpet" => t!("Interior carpet"),
        "ladder" => t!("Ladder"),
        "materialPlastic" => t!("Plastic"),
        "materialSteel" | "ui_colorStainlessSteel" => t!("Stainless steel"),
        "mirrors" => t!("Mirrors"),
        "mudflaps" => t!("Mud flaps"),
        "olive" => t!("Olives"),
        "packer" => t!("Packer"),
        "panoramaWindow" => t!("Panorama window"),
        "pickup" => t!("Pickup"),
        "pipe" => t!("Discharge pipe"),
        "reverseDriving" => t!("Reverse driving"),
        "ridgeMarker" => t!("Row markers"),
        "rimColor" => t!("Rim color"),
        "rims" => t!("Rims"),
        "roller" => t!("Roller"),
        "roof" => t!("Roof"),
        "safetyBeacon" => t!("Warning light"),
        "safetyFrame" => t!("Safety frame"),
        "secondDoor" => t!("Second door"),
        "seederUnit" => t!("Seeder unit"),
        "sideGuards" => t!("Side guards"),
        "silageAdditives" => t!("Silage additive tank"),
        "spareWheel" => t!("Spare wheel"),
        "spreaderSystem" => t!("Spreading system"),
        "sunshield" => t!("Sun visor"),
        "supportRoller" => t!("Support roller"),
        "swathCurtain" => t!("Swath curtain"),
        "tandemLong" => t!("Tandem, long"),
        "tandemShort" => t!("Tandem, short"),
        "tank" => t!("Tank"),
        "tines" => t!("Tines"),
        "tireRoller" => t!("Tire roller"),
        "toothRoller" => t!("Tooth packer roller"),
        "topRingRoller" => t!("Top ring roller"),
        "trackSetup" => t!("Tracks"),
        "trackTines" => t!("Track eradicators"),
        "trailerHitch" => t!("Trailer hitch"),
        "trapezoidalRingRoller" => t!("Trapezoidal ring roller"),
        "tridemLong" => t!("Tridem, long"),
        "tridemShort" => t!("Tridem, short"),
        "value6mSpreadingUnit" => t!("Spreading unit 6 m"),
        "valueCMixShare100mm" => t!("C-Mix share 100 mm"),
        "valueCMixShare80mm" => t!("C-Mix share 80 mm"),
        "valueCamouflage" => t!("Camouflage"),
        "valueCrawler" => t!("Crawler tracks"),
        "valueCrawlerBroad" => t!("Wide crawler tracks"),
        "valueDefault" => t!("Default"),
        "valueDesign01" => t!("Design 1"),
        "valueDesign02" => t!("Design 2"),
        "valueDesign03" => t!("Design 3"),
        "valueDesign04" => t!("Design 4"),
        "valueDesign05" => t!("Design 5"),
        "valueDesign06" => t!("Design 6"),
        "valueDesign07" => t!("Design 7"),
        "valueDuckFootShare320mm" => t!("Duckfoot share 320 mm"),
        "valueElectricCapacityX" => t!("%s kWh"),
        "valueNone" | "valueNone02" | "valueWithout" | "valueEmpty" => t!("Without"),
        "valueFingerBodyShares" => t!("Slatted moldboards"),
        "valueLeftLoading" => t!("Loading from the left"),
        "valueLongPipe" => t!("Long pipe"),
        "valuePowerTakeOff" => t!("Power take-off"),
        "valueShortPipe" => t!("Short pipe"),
        "valueSmall" => t!("Small"),
        "valueSowingMachine" | "typeDesc_sowingMachine" => t!("Seeder"),
        "valueSpreadingDiscs" => t!("Spreading discs"),
        "valueTinted" => t!("Tinted"),
        "valueTracksWeights" => t!("Tracks with weights"),
        "valueTrailer0L" => t!("Flatbed trailer"),
        "valueTwinWheelsAll" => t!("Twin wheels"),
        "valueTwinWheelsAllWeights" => t!("Twin wheels with wheel weights"),
        "valueTwinWheelsBack" => t!("Twin wheels rear"),
        "valueTwinWheelsBackNarrow" => t!("Narrow twin wheels rear"),
        "valueTwinWheelsFront" => t!("Twin wheels front"),
        "valueTwinWheelsNarrow" => t!("Narrow twin wheels"),
        "valueUniversalShares" => t!("Universal moldboards"),
        "valueWheelBroad" => t!("Wide tires"),
        "valueWheelBroadWeights" => t!("Wide tires with wheel weights"),
        "valueWheelCommunal" => t!("Municipal tires"),
        "valueWheelMedium" => t!("Medium tires"),
        "valueWheelMediumWeights" => t!("Medium tires with wheel weights"),
        "valueWheelNarrow" => t!("Row crop tires"),
        "valueWheelNarrow1500mm" => t!("Row crop tires (1500 mm)"),
        "valueWheelWeights" => t!("Wheel weights"),
        "valueWide" | "valueBig" => t!("Large"),
        "valueWingShare350mm" => t!("Wing share 350 mm"),
        "valueWrapperBaleOnEnd" => t!("With bale turner"),
        "valueYes" | "ui_yes" => t!("Yes"),
        "valueNo" | "ui_no" => t!("No"),
        "warningSigns" => t!("Warning signs"),
        "weeder" => t!("Weeder"),
        "windows" => t!("Windows##vehicle"),
        "worklight" => t!("Work light"),
        "wrappingAnimation" => t!("Wrapping mechanism"),
        "consumable_lizardFoilWrap" => t!("Film binding"),
        "consumable_lizardNetWrap" => t!("Standard net"),
        "consumable_lizardTwine" => t!("Standard twine"),
        "consumable_raniPlastBlack" => t!("RaniWrap, black"),
        "consumable_raniPlastGreen" => t!("RaniWrap, green"),
        "consumable_raniPlastNatureGreen" => t!("RaniWrap, nature green"),
        "consumable_raniPlastWhite" => t!("RaniWrap, white"),
        "fillType_onion" => t!("Onions"),
        "fillType_potato" => t!("Potatoes"),
        "fillType_seeds" => t!("Seeds"),
        "info_tipSideBack" => t!("Rear"),
        "info_tipSideLeft" => t!("Left"),
        "info_tipSideRight" => t!("Right"),
        "shopItem_frontloaderBaleFork" => t!("Bale fork"),
        "shopItem_telehandlerBaleGrab" => t!("Bale grab"),
        "storeItem_headerTrailer" => t!("Header trailer"),
        "shop_combinations" => t!("Combinations"),
        "shop_configuration" => t!("Configuration"),
        "typeDesc_car" => t!("Car"),
        "typeDesc_trailer" => t!("Trailer"),
        "ui_brands" => t!("Brand"),
        "ui_colorBeige" => t!("Beige"),
        "ui_colorBlack" => t!("Black"),
        "ui_colorBlue" => t!("Blue"),
        "ui_colorBrown" => t!("Brown"),
        "ui_colorChrome" => t!("Chrome"),
        "ui_colorGreen" => t!("Green"),
        "ui_colorGreenLight" => t!("Light green"),
        "ui_colorGrey" => t!("Gray"),
        "ui_colorNatureGreen" => t!("Nature green"),
        "ui_colorOrange" => t!("Orange"),
        "ui_colorRed" => t!("Red"),
        "ui_colorSilver" => t!("Silver"),
        "ui_colorSpecial" => t!("Special color"),
        "ui_colorWhite" => t!("White"),
        "ui_colorYellow" => t!("Yellow"),
        "unit_mShort" => t!("m"),
        "unit_literShort" => t!("l"),
        "warning_lowerBunkerFirst" => t!("Lower the hopper first"),
        "warning_motorBatteryEmpty" => t!("Battery empty"),
        _ => return None,
    })
}
