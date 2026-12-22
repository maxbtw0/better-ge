//! Explicit converter mappings take precedence over statistical proposals.
pub(super) fn sound(name: &str) -> Option<&'static str> {
    Some(match name {
        "transmissionHarvester" => "transmissionHarvester01",
        "SWITCH_TURNLIGHT" => "switchTurnlight",
        "HEADER_ATTACH_01" => "headerAttach01",
        "HONK_JD6250R" => "honkJohnDeere6250R",
        "HONK_JD8400R" => "honkJohnDeere8400R",
        "HONK_IDEAL9T" => "honkIdeal9T",
        "HONK_TRUCK" => "honkTruck",
        "FORAGE_HARVESTER_NH_TOOL_START" => "forageHarvesterNewHollandToolStart",
        "FORAGE_HARVESTER_NH_TOOL_STOP" => "forageHarvesterNewHollandToolStop",
        "FORAGE_HARVESTER_NH_TOOL_WORK" => "forageHarvesterNewHollandToolWork",
        "defaultHydraulicSound" => "hydraulicOpen02",
        "hydraulicLayerTone" => "hydraulicClose01",
        "FORAGE_WAGON_01" => "tractorPTO",
        "ATTACH_01" => "attach01",
        "WATER_SPLASH_01" => "waterSplash01",
        "SWITCH_01" => "switch01",
        "SWITCH_TURNLIGHT_JD" => "switchTurnlightJD",

        "BALER_GRAB_01" => "balerGrab01",
        "BALER_KNOT_CLEANING" => "balerKnotCleaning",
        "BALER_UNLOAD" => "balerUnload",
        "BALE_WRAPPING_01" => "baleWrapping01",
        "BALE_WRAPPING_START" => "baleWrappingStart01",
        "DEFAULT_PLOW_TURN" => "defaultPlowTurn",
        "DEFAULT_PLOW_WORK" => "defaultPlowWork",
        "DEFAULT_MANURE_SPREADER_02" => "defaultManureSpreader02",
        "SILAGE_MIX_START_01" => "silageMixStart01",
        "SILAGE_MIX_STOP_01" => "silageMixStop01",
        "HONK_CASEIH_MAXXUM" => "honkCaseihMaxxum",
        "HONK_TRAIN" => "honkTrain",
        "HONK_FENDT511C" => "honkFendt511C",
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
        "STRAWBLOWER_START" | "STRAWBLOWER_ANDERSON_START" => "strawblowerStart",
        "STRAWBLOWER_STOP" | "STRAWBLOWER_ANDERSON_STOP" => "strawblowerStop",
        "STRAWBLOWER_WORK" | "STRAWBLOWER_ANDERSON_WORK" => "strawblowerWork",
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
        "hydraulicPiston01" => "hydraulicOpen01",
        "foldStopMed01" => "hydraulicClose02",
        "foldStartSm02" => "hydraulicSmallOpen",
        "foldStopSm01" => "hydraulicSmallClose",
        "BALE_WRAPPING_STOP" => "baleWrappingStop01",
        _ => return None,
    })
}

/// FS22 templates for small parts were quieter or higher copies that FS25 lacks.
/// Returns the remaining template with its volume and pitch factor.
pub(super) fn small_sound(name: &str) -> Option<(&'static str, f32, f32)> {
    Some(match name {
        "clackVar2Small" => ("clackVar2", 1.0, 2.5),
        "loopLayer1Small" => ("loopLayer1", 0.5, 2.0),
        _ => return None,
    })
}

pub(super) fn asset(old: &str) -> Option<&'static str> {
    Some(match old {
        "vehicles/johnDeere/series7810/sounds/series7810.xml" => {
            "vehicles/johnDeere/series7R/sounds/series7R.xml"
        }
        "vehicles/claas/lexion8000/sounds/lexion8000.xml" => {
            "vehicles/claas/lexion8900/sounds/lexion8000.xml"
        }
        // The most frequent choice on the vehicles that both games contain.
        "shared/assets/upperLinks/walterscheid04.i3d" => {
            "shared/assets/upperLinks/walterscheidHO_140_750.xml"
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

        "shared/assets/upperLinks/walterscheid01.i3d" => {
            "shared/assets/upperLinks/walterscheidSO_65_460.xml"
        }
        "shared/assets/upperLinks/walterscheid02.i3d" => {
            "shared/assets/upperLinks/walterscheidSO_65_660.xml"
        }
        "shared/assets/upperLinks/walterscheid03.i3d" => {
            "shared/assets/upperLinks/walterscheidHO_90_600.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightOval_01_front.xml"
        | "shared/assets/lights/hella/hellaWorkingLightOval_01_back.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight01.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightRound_01_front.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight02.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightSquare_01_back.xml"
        | "shared/assets/lights/hella/hellaWorkingLightSquare_01_front.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight05.xml"
        }
        "shared/assets/lights/hella/hellaWorkingLightSquare_02_back.xml" => {
            "shared/assets/lights/hella/hellaWorkingLight06.xml"
        }
        "objects/pallets/bonsilage/bonsilagePallet.xml" => {
            "objects/pallets/silageAdditive/multiPurchasePallet_silageAdditivePallet.xml"
        }
        "sounds/tools/cotton_transporter/cotton_load_loop.ogg" => {
            "sounds/tools/cotton_transporter/attCottonLoadLoop_01.ogg"
        }
        _ => return None,
    })
}
