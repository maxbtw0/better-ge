use super::{Document, Path};
use i3dxml::NodeId;

// Only replace known legacy assets when absent from the installed game.
// Log substitute models so that their mounting positions can be checked.
pub(super) fn remap(xml: &mut Document, n: NodeId, data: &Path, log: &mut Vec<String>) {
    let key = match xml.tag(n) {
        "gearbox" | "motor" | "alarmSound" => "file",
        "sharedLight" | "sounds" | "dynamicallyLoadedPart" | "crawler" => "filename",
        "combination" | "lockPosition" => "xmlFilename",
        _ if xml
            .get_raw(n, "file")
            .is_some_and(|p| p.ends_with(".ogg") || p.ends_with(".wav") || p.ends_with(".gls")) =>
        {
            "file"
        }
        _ => return,
    };
    let Some(old) = xml.get_raw(n, key).and_then(|v| v.strip_prefix("$data/")) else {
        return;
    };
    let sound = key == "file" || xml.tag(n) == "sounds";
    let new = match old {
        "vehicles/johnDeere/series7810/sounds/series7810.xml" => {
            "vehicles/johnDeere/series7R/sounds/series7R.xml"
        }
        "vehicles/claas/lexion8000/sounds/lexion8000.xml" => {
            "vehicles/claas/lexion8900/sounds/lexion8000.xml"
        }
        "shared/assets/lights/lizard/rearLight54_left1.xml" => {
            "shared/assets/lights/lizard/rearLight54_left01.xml"
        }
        "shared/assets/lights/lizard/rearLight54_right1.xml" => {
            "shared/assets/lights/lizard/rearLight54_right01.xml"
        }
        "shared/assets/lights/lizard/workingLight12_reverse.xml" => {
            "shared/assets/lights/lizard/workingLight12.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightRound_01_back.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight02.xml"
        }
        "shared/crawlers/johnDeere/t560Crawler/t560Crawler.xml" => {
            "shared/crawlers/johnDeere/seriesS7Crawler/seriesS7Crawler.xml"
        }
        "shared/crawlers/johnDeere/x9_1100Crawler/x9_1100Crawler_eu.xml" => {
            "shared/crawlers/johnDeere/seriesX9Crawler/seriesX9Crawler_eu.xml"
        }
        "shared/assets/starfire.i3d" => "vehicles/johnDeere/shared/starFire6000/starFire6000.i3d",
        "vehicles/johnDeere/t560/sounds/t560.xml" => {
            "vehicles/johnDeere/seriesS7/sounds/seriesS7.xml"
        }
        "vehicles/valtra/aSeries/sounds/aSeries_loop.gls" => {
            "vehicles/valtra/tSeries/sounds/tSeries_loop.gls"
        }
        "vehicles/valtra/aSeries/sounds/Cabin_loop.gls" => {
            "vehicles/valtra/tSeries/sounds/Cabin_loop.gls"
        }
        "vehicles/fendt/favorit500/sounds/favorit500_loop.gls" => {
            "vehicles/fendt/vario300/sounds/vario300_loop.gls"
        }
        "vehicles/manitou/mlt737/sounds/mlt737_loop.gls" => {
            "vehicles/manitou/mlt841/sounds/mlt841_loop.gls"
        }
        "sounds/vehicles/switch/blinker_holmerTerraVariant435.ogg" => {
            "sounds/vehicles/switch/vehBlinkerHolmerTerraVariant435TurnOn_01.ogg"
        }
        "sounds/vehicles/transmission/transmissionLoop.wav" => {
            "sounds/vehicles/transmission/vehTransmissionLoop_01.ogg"
        }
        "sounds/vehicles/transmission/hydrostaticTransmission.wav" => {
            "sounds/vehicles/transmission/vehHydrostaticTransmission_01.ogg"
        }
        "vehicles/nardi/n60_30/n60_30.xml" => "vehicles/nardi/n70_30/n70_30.xml",
        "vehicles/nardi/n60_40/n60_40.xml" => "vehicles/nardi/n70_40/n70_40.xml",
        "vehicles/nardi/n40b/n40b.xml" => "vehicles/nardi/n40bx/n40bx.xml",
        "vehicles/claas/orbis750/orbis750.xml" => "vehicles/kemper/plus375/plus375.xml",
        "vehicles/claas/lexion8000/lexion8000.xml" => "vehicles/claas/lexion8900/lexion8900.xml",
        "vehicles/claas/trion750/trion750.xml" => "vehicles/claas/lexion6900/lexion6900.xml",
        _ if sound => "",
        _ => return,
    };
    let file = data.join(old);
    if file.is_file() || (sound && old.ends_with(".wav") && file.with_extension("ogg").is_file()) {
        return;
    }
    let available = !new.is_empty() && data.join(new).is_file();
    if sound {
        let replacement = available.then(|| format!("$data/{new}"));
        super::super::missing_sound(log, &format!("$data/{old}"), replacement.as_deref());
    } else if available {
        log.push(format!("LS25-Ersatz für {old} → {new}"));
    }
    if available {
        xml.set(n, key, &format!("$data/{new}"));
    }
}

pub(super) fn sound(name: &str) -> Option<&'static str> {
    Some(match name {
        "BALER_GRAB_01" => "balerGrab01",
        "BALER_KNOT_CLEANING" => "balerKnotCleaning",
        "BALER_UNLOAD" => "balerUnload",
        "BALE_WRAPPING_01" => "baleWrapping01",
        "BALE_WRAPPING_02" => "baleWrapping02",
        "BALE_WRAPPING_STOP_02" => "baleWrappingStop02",
        "DEFAULT_SPRAYER" => "defaultSprayer",
        "DEFAULT_CULTIVATOR_WORK" => "defaultCultivatorWork",
        "DEFAULT_MOWER_START" => "defaultMowerStart",
        "DEFAULT_MOWER_STOP" => "defaultMowerStop",
        "DEFAULT_MOWER_WORK" => "defaultMowerWork",
        "DEFAULT_SOWING_AIR_BLOWER" => "defaultSowingAirBlower",
        "DEFAULT_SOWING_WORK" => "defaultSowingWork",
        "DEFAULT_SPREADER" => "defaultSpreader",
        "DEFAULT_TEDDER" => "defaultTedder",
        "DEFAULT_TEDDER_UNPOWERED" => "defaultTedderUnpowered",
        "HARVESTER_TOOL_START" => "harvesterToolStart",
        "HARVESTER_TOOL_STOP" => "harvesterToolStop",
        "HARVESTER_TOOL_WORK" => "harvesterToolWork",
        "HONK_CLAAS_JAGUAR" => "honkClaasJaguar",
        "HONK_GRIMME" => "honkGrimme",
        "HONK_KRONE_BIGM" => "honkKroneBigM",
        "HONK_MANITOU" => "honkManitou",
        "HONK_STEYR" => "honkSteyr",
        "MEADOW_ROLLER_WORK" => "meadowRollerWork",
        "REVERSE_BEEP_01" => "reverseBeep01",
        "ROLLBELT_ALARM" => "rollbeltAlarm",
        "ROLLBELT_LOOP" => "rollbeltLoop",
        "ROLLBELT_WORK_START" => "rollbeltWorkStart",
        "ROLLBELT_WORK_STOP" => "rollbeltWorkStop",
        "STRAWBLOWER_START" => "strawblowerStart",
        "STRAWBLOWER_STOP" => "strawblowerStop",
        "STRAWBLOWER_WORK" => "strawblowerWork",
        "BALER_WRAPPING_START" => "balerWrappingStart02",
        "MOVING_PART_SOUND" => "hydraulicOpen01",
        "REVERSE_BEEP_03" => "reverseBeep02",
        "defaultHydraulicHarvesters" => "hydraulicOpen03",
        "defaultHydraulicSmall" => "hydraulicSmallOpen",
        "foldStartMed01" => "foldStartMed02",
        "foldStartSm01" => "hydraulicSmallOpen",
        "foldStopMed02" => "hydraulicClose02",
        "foldStopSm02" => "hydraulicSmallClose",
        "grainTankFill" => "grainTankMediumFill",
        "hydraulicLayerTone2" => "hydraulicClose02",
        "hydraulicLayerTone3" => "hydraulicClose03",
        "lowStartGroundMed01" => "hydraulicClose02",
        "raiseGroundMed01" => "hydraulicOpen02",
        "switch" => "switch01",
        _ => return None,
    })
}
